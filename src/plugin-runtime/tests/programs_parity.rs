mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::TempDir;
use flate2::Compression;
use flate2::write::GzEncoder;
use hikari_base64::encode as b64_encode;
use hikari_minisign::sha256_hex;
use hikari_plugin_protocol::manifest::{
    Confinement, Manifest, Program, ProgramDownload, ProgramRun,
};
use hikari_plugin_runtime::net::{HttpRequest, HttpResponse, HttpTransport, NetError};
use hikari_plugin_runtime::package::this_platform;
use hikari_plugin_runtime::program_downloads::PluginProgramDownloads;
use hikari_plugin_runtime::programs::{
    HandedFile, PluginProgramContext, PluginPrograms, ProgramCaller, ProgramEncoding, ProgramEvent,
    ProgramRunRequest, ProgramSandbox,
};
use serde_json::{Map, json};

const HELPER_EXE: &str = env!("CARGO_BIN_EXE_hikari-plugin-program-test-helper");

struct EnvAllowlistSandbox;

impl ProgramSandbox for EnvAllowlistSandbox {
    fn configure(&self, cmd: &mut Command, allow_read: &[PathBuf], _allow_write: &[PathBuf]) {
        if let Ok(joined) = std::env::join_paths(allow_read) {
            cmd.env("HIKARI_TEST_ALLOWED_READ", joined);
        }
    }
}

struct ProgramsFixture {
    root: TempDir,
    programs: PluginPrograms,
    log: Arc<Mutex<Vec<String>>>,
    events: Arc<Mutex<Vec<ProgramEvent>>>,
    downloaded: Arc<Mutex<Option<PathBuf>>>,
}

impl ProgramsFixture {
    fn new(tag: &str) -> Self {
        let root = TempDir::new(tag);
        let pkg_bin = root.path.join("package").join("bin");
        fs::create_dir_all(&pkg_bin).unwrap();
        let helper_name = Path::new(HELPER_EXE)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let bundled = pkg_bin.join(&helper_name);
        fs::copy(HELPER_EXE, &bundled).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bundled, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let plat = this_platform().to_owned();
        let make_prog = |id: &str, args: &[&str]| -> Program {
            let mut platforms = BTreeMap::new();
            platforms.insert(
                plat.clone(),
                ProgramRun {
                    path: format!("bin/{helper_name}"),
                    download: None,
                    args: args.iter().map(|s| (*s).to_owned()).collect(),
                    env: Vec::new(),
                },
            );
            Program {
                id: id.to_owned(),
                title: format!("Test {id}"),
                platforms,
                network: false,
                api: false,
                confinement: Confinement::Container,
            }
        };

        let mut manifest = Manifest {
            id: "tester".to_owned(),
            name: "Tester".to_owned(),
            ..Default::default()
        };
        manifest.permissions.programs = Some("Tests".to_owned());
        manifest.programs = vec![
            make_prog("echo", &["echo"]),
            make_prog("args", &["args", "${setting:name}", "${package}"]),
            make_prog("lines", &["lines"]),
            make_prog("read", &["read"]),
            make_prog("flood", &["flood"]),
            make_prog("noisy", &["noisy"]),
            make_prog("sleep", &["sleep"]),
        ];
        let mut elsewhere = make_prog("elsewhere", &[]);
        elsewhere.platforms.clear();
        elsewhere.platforms.insert(
            "plan9-x64".to_owned(),
            ProgramRun {
                path: "bin/nothing".to_owned(),
                download: None,
                args: Vec::new(),
                env: Vec::new(),
            },
        );
        manifest.programs.push(elsewhere);

        let mut dl_prog = make_prog("downloaded", &[]);
        dl_prog.platforms.insert(
            plat,
            ProgramRun {
                path: String::new(),
                download: Some(ProgramDownload {
                    url: "https://example.com/a.zip".to_owned(),
                    sha256: "a".repeat(64),
                    size: 10,
                    archive: "zip".to_owned(),
                    entry: format!("bin/{helper_name}"),
                }),
                args: Vec::new(),
                env: Vec::new(),
            },
        );
        manifest.programs.push(dl_prog);

        let log = Arc::new(Mutex::new(Vec::new()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let downloaded: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));

        let pkg_dir = root.path.join("package");
        let data_dir = root.path.join("data");
        let cache_dir = root.path.join("cache");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&cache_dir).unwrap();

        let mut settings = Map::new();
        settings.insert("name".to_owned(), json!("Ann"));

        let ctx = PluginProgramContext {
            manifest,
            package_dir: pkg_dir,
            data_dir,
            cache_dir,
            settings,
        };

        let log_cb = Arc::clone(&log);
        let events_cb = Arc::clone(&events);
        let dl_cb = Arc::clone(&downloaded);
        let programs = PluginPrograms::new(
            move |id| (id == "tester").then(|| ctx.clone()),
            move |_, _| dl_cb.lock().unwrap().clone(),
            Arc::new(EnvAllowlistSandbox),
            move |_, line| log_cb.lock().unwrap().push(line.to_owned()),
            move |ev| events_cb.lock().unwrap().push(ev),
        );

        Self {
            root,
            programs,
            log,
            events,
            downloaded,
        }
    }

    fn caller() -> ProgramCaller {
        ProgramCaller {
            id: "plugin:tester".to_owned(),
            programs: true,
        }
    }

    fn wait_for_events(&self, pred: impl Fn(&[ProgramEvent]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if pred(&self.events.lock().unwrap()) {
                return;
            }
            thread::sleep(Duration::from_millis(15));
        }
        panic!("timed out waiting for program events");
    }
}

// parity: PluginProgramsTests::runAnswersOutputAndExitCode
#[test]
fn run_answers_output_and_exit_code() {
    let f = ProgramsFixture::new("prog-echo");
    let out = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "echo".to_owned(),
                stdin: "hello".to_owned(),
                ..Default::default()
            },
        )
        .expect("echo runs");
    assert_eq!(out.exit_code, 3);
    assert_eq!(out.stdout, "hello");
    assert_eq!(out.stderr.replace("\r\n", "\n"), "a warning\n");
    assert_eq!(out.encoding, ProgramEncoding::Utf8);
    assert_eq!(*f.log.lock().unwrap(), vec!["a warning".to_owned()]);
}

// parity: PluginProgramsTests::runTakesAndGivesBase64
#[test]
fn run_takes_and_gives_base64() {
    let f = ProgramsFixture::new("prog-b64");
    let payload = b64_encode(&[0x00, 0xff]);
    let out = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "echo".to_owned(),
                stdin: payload.clone(),
                encoding: ProgramEncoding::Base64,
                ..Default::default()
            },
        )
        .expect("base64 echo runs");
    assert_eq!(out.stdout, payload);
    assert_eq!(out.encoding, ProgramEncoding::Base64);
}

// parity: PluginProgramsTests::argumentsExpandAndTheEnvironmentIsBare
#[test]
fn arguments_expand_and_the_environment_is_bare() {
    let f = ProgramsFixture::new("prog-args");
    let out = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "args".to_owned(),
                args: vec!["${data}".to_owned(), "${nothing}".to_owned()],
                ..Default::default()
            },
        )
        .expect("args runs");
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 6, "stdout={:?}", out.stdout);
    assert_eq!(lines[0], "Ann");
    assert_eq!(lines[1], f.root.path.join("package").to_string_lossy());
    assert_eq!(lines[2], f.root.path.join("data").to_string_lossy());
    assert_eq!(lines[3], "${nothing}");
    assert_eq!(
        lines[4],
        format!(
            "TEMP={}",
            f.root.path.join("cache").join("tmp").to_string_lossy()
        )
    );
    assert_eq!(lines[5], "SECRET=unset");
}

// parity: PluginProgramsTests::aFileHandedOverIsReadableAndOthersAreNot
#[test]
fn a_file_handed_over_is_readable_and_others_are_not() {
    let f = ProgramsFixture::new("prog-file");
    let handed = f.root.path.join("handed.txt");
    let other = f.root.path.join("other.txt");
    fs::write(&handed, "inside").unwrap();
    fs::write(&other, "outside").unwrap();

    let ok = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "read".to_owned(),
                args: vec!["${file:0}".to_owned()],
                files: vec![HandedFile {
                    path: handed,
                    writable: false,
                }],
                ..Default::default()
            },
        )
        .expect("handed file reads");
    assert_eq!(ok.exit_code, 0);
    assert_eq!(ok.stdout, "inside");

    let denied = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "read".to_owned(),
                args: vec![other.to_string_lossy().into_owned()],
                ..Default::default()
            },
        )
        .expect("undeclared path runs and is denied by sandbox");
    assert_eq!(denied.exit_code, 2);
}

// parity: PluginProgramsTests::aFileIndexOutOfRangeIsInvalid
#[test]
fn a_file_index_out_of_range_is_invalid() {
    let f = ProgramsFixture::new("prog-bad-idx");
    let err = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "read".to_owned(),
                args: vec!["${file:1}".to_owned()],
                ..Default::default()
            },
        )
        .expect_err("out of range file placeholder must fail");
    assert_eq!(err.code(), "invalid_params");
}

// parity: PluginProgramsTests::runEndsAProgramThatTakesTooLong
#[test]
fn run_ends_a_program_that_takes_too_long() {
    let f = ProgramsFixture::new("prog-timeout");
    let err = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "sleep".to_owned(),
                timeout_ms: Some(250),
                ..Default::default()
            },
        )
        .expect_err("sleeping program must time out");
    assert_eq!(err.reason(), Some("timed_out"));
}

// parity: PluginProgramsTests::runRefusesTooMuchOutput
#[test]
fn run_refuses_too_much_output() {
    let f = ProgramsFixture::new("prog-flood");
    let err = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "flood".to_owned(),
                ..Default::default()
            },
        )
        .expect_err("flooding program must be refused");
    assert_eq!(err.reason(), Some("too_large"));
}

// parity: PluginProgramsTests::stderrReachesTheLogAtTwentyLinesAMinute
#[test]
fn stderr_reaches_the_log_at_twenty_lines_a_minute() {
    let f = ProgramsFixture::new("prog-noisy");
    let out = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "noisy".to_owned(),
                ..Default::default()
            },
        )
        .expect("noisy runs");
    assert_eq!(out.exit_code, 0);
    let logged = f.log.lock().unwrap();
    assert_eq!(logged.len(), 20);
    assert_eq!(logged[0], "line 0");
}

// parity: PluginProgramsTests::programsThatCantRunHereAreUnavailable
#[test]
fn programs_that_cant_run_here_are_unavailable() {
    let f = ProgramsFixture::new("prog-unavail");
    let plat_err = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "elsewhere".to_owned(),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(plat_err.reason(), Some("platform"));

    let dl_err = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "downloaded".to_owned(),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(dl_err.reason(), Some("not_downloaded"));

    let unknown = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "nope".to_owned(),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(unknown.code(), "not_found");
}

// parity: PluginProgramsTests::aDownloadedProgramRunsFromWhereItIsKept
#[test]
fn a_downloaded_program_runs_from_where_it_is_kept() {
    let f = ProgramsFixture::new("prog-dl-run");
    let name = Path::new(HELPER_EXE)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let kept = f.root.path.join("kept").join("0123").join("bin").join(name);
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::copy(HELPER_EXE, &kept).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&kept, fs::Permissions::from_mode(0o755)).unwrap();
    }
    *f.downloaded.lock().unwrap() = Some(kept);

    let out = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "downloaded".to_owned(),
                args: vec!["args".to_owned()],
                ..Default::default()
            },
        )
        .expect("downloaded program runs");
    assert_eq!(out.exit_code, 0);
}

// parity: PluginProgramsTests::onlyPluginsWithThePermissionRunPrograms
#[test]
fn only_plugins_with_the_permission_run_programs() {
    let f = ProgramsFixture::new("prog-perm");
    let without = ProgramCaller {
        id: "plugin:tester".to_owned(),
        programs: false,
    };
    let err = f
        .programs
        .run(
            &without,
            &ProgramRunRequest {
                program: "echo".to_owned(),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(err.code(), "not_granted");

    let ai = ProgramCaller {
        id: "ai:chat".to_owned(),
        programs: true,
    };
    let ai_err = f
        .programs
        .start(
            &ai,
            &ProgramRunRequest {
                program: "echo".to_owned(),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(ai_err.code(), "not_granted");
}

// parity: PluginProgramsTests::aStartedProgramTalksThroughEvents
#[test]
fn a_started_program_talks_through_events() {
    let f = ProgramsFixture::new("prog-events");
    let proc_id = f
        .programs
        .start(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "lines".to_owned(),
                ..Default::default()
            },
        )
        .expect("starts lines");
    f.programs
        .send(
            &ProgramsFixture::caller(),
            &proc_id,
            Some("one\n"),
            ProgramEncoding::Utf8,
            false,
        )
        .expect("send line");
    f.wait_for_events(|evs| {
        evs.iter().any(|e| {
            matches!(
                e,
                ProgramEvent::Output {
                    stream: "stdout",
                    data,
                    ..
                } if data.replace("\r\n", "\n") == "got one\n"
            )
        })
    });

    f.programs
        .send(
            &ProgramsFixture::caller(),
            &proc_id,
            None,
            ProgramEncoding::Utf8,
            true,
        )
        .expect("close stdin");
    f.wait_for_events(|evs| {
        evs.iter().any(|e| {
            matches!(
                e,
                ProgramEvent::Exited {
                    exit_code: 0,
                    stopped: false,
                    ..
                }
            )
        })
    });

    let after = f
        .programs
        .send(
            &ProgramsFixture::caller(),
            &proc_id,
            Some("x"),
            ProgramEncoding::Utf8,
            false,
        )
        .unwrap_err();
    assert_eq!(after.code(), "not_found");
}

// parity: PluginProgramsTests::stopEndsAStartedProgram
#[test]
fn stop_ends_a_started_program() {
    let f = ProgramsFixture::new("prog-stop");
    let proc_id = f
        .programs
        .start(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "sleep".to_owned(),
                ..Default::default()
            },
        )
        .expect("starts sleep");
    let stranger = ProgramCaller {
        id: "plugin:stranger".to_owned(),
        programs: true,
    };
    assert_eq!(
        f.programs.stop(&stranger, &proc_id).unwrap_err().code(),
        "not_found"
    );
    f.programs
        .stop(&ProgramsFixture::caller(), &proc_id)
        .expect("owner stops sleep");
    f.wait_for_events(|evs| {
        evs.iter()
            .any(|e| matches!(e, ProgramEvent::Exited { stopped: true, .. }))
    });
}

// parity: PluginProgramsTests::aPluginKeepsAtMostEightRunning
#[test]
fn a_plugin_keeps_at_most_eight_running() {
    let f = ProgramsFixture::new("prog-limit8");
    for _ in 0..8 {
        f.programs
            .start(
                &ProgramsFixture::caller(),
                &ProgramRunRequest {
                    program: "sleep".to_owned(),
                    ..Default::default()
                },
            )
            .expect("starts sleep");
    }
    let ninth = f
        .programs
        .start(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "sleep".to_owned(),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(ninth.reason(), Some("too_many"));
    assert_eq!(f.programs.started("tester"), 8);

    f.programs.end("tester");
    assert_eq!(f.programs.started("tester"), 0);
}

struct MockDownloadTransport {
    requests: Mutex<Vec<HttpRequest>>,
    responses: Mutex<Vec<Result<HttpResponse, NetError>>>,
}

impl MockDownloadTransport {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            requests: Mutex::new(Vec::new()),
            responses: Mutex::new(Vec::new()),
        })
    }

    fn enqueue(&self, status: u16, body: Vec<u8>) {
        self.responses.lock().unwrap().push(Ok(HttpResponse {
            status,
            url: "https://example.com/dl/tool".to_owned(),
            headers: BTreeMap::new(),
            body,
        }));
    }
}

impl HttpTransport for MockDownloadTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, NetError> {
        self.requests.lock().unwrap().push(request.clone());
        self.responses.lock().unwrap().remove(0)
    }
}

fn manifest_for_download(bytes: &[u8], archive: &str, entry: &str) -> Manifest {
    let mut platforms = BTreeMap::new();
    platforms.insert(
        this_platform().to_owned(),
        ProgramRun {
            path: String::new(),
            download: Some(ProgramDownload {
                url: "https://example.com/dl/tool".to_owned(),
                sha256: sha256_hex(bytes),
                size: bytes.len() as i64,
                archive: archive.to_owned(),
                entry: entry.to_owned(),
            }),
            args: Vec::new(),
            env: Vec::new(),
        },
    );
    let mut m = Manifest {
        id: "tester".to_owned(),
        name: "Tester".to_owned(),
        ..Default::default()
    };
    m.programs.push(Program {
        id: "tool".to_owned(),
        title: "Tool".to_owned(),
        platforms,
        network: false,
        api: false,
        confinement: Confinement::Container,
    });
    m
}

fn first_run(m: &Manifest) -> &ProgramRun {
    m.programs[0].platforms.get(this_platform()).unwrap()
}

fn build_tar_gz(entry_path: &str, content: &[u8]) -> Vec<u8> {
    let mut tar = Vec::new();
    let mut hdr = [0u8; 512];
    let name = entry_path.as_bytes();
    hdr[..name.len()].copy_from_slice(name);
    hdr[100..108].copy_from_slice(b"0000755\0");
    hdr[108..116].copy_from_slice(b"0000000\0");
    hdr[116..124].copy_from_slice(b"0000000\0");
    let size_oct = format!("{:011o}\0", content.len());
    hdr[124..136].copy_from_slice(size_oct.as_bytes());
    hdr[136..148].copy_from_slice(b"00000000000\0");
    hdr[148..156].copy_from_slice(b"        ");
    hdr[156] = b'0';
    hdr[257..263].copy_from_slice(b"ustar\0");
    hdr[263..265].copy_from_slice(b"00");
    let sum: u32 = hdr.iter().map(|&b| u32::from(b)).sum();
    let sum_oct = format!("{sum:06o}\0 ");
    hdr[148..156].copy_from_slice(sum_oct.as_bytes());
    tar.extend_from_slice(&hdr);
    tar.extend_from_slice(content);
    let rem = content.len() % 512;
    if rem != 0 {
        tar.extend(std::iter::repeat_n(0u8, 512 - rem));
    }
    tar.extend(std::iter::repeat_n(0u8, 1024));
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&tar).unwrap();
    enc.finish().unwrap()
}

fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cd = Vec::new();
    for &(name, data) in entries {
        let local_off = out.len() as u32;
        let name_b = name.as_bytes();
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_b);
        out.extend_from_slice(data);

        cd.extend_from_slice(b"PK\x01\x02");
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&local_off.to_le_bytes());
        cd.extend_from_slice(name_b);
    }
    let cd_off = out.len() as u32;
    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

// parity: PluginProgramDownloadsTests::aProgramThatChecksOutIsKeptAndRuns
#[test]
fn a_program_that_checks_out_is_kept_and_runs() {
    let dir = TempDir::new("dl-ok");
    let transport = MockDownloadTransport::new();
    let bytes = b"binary payload".to_vec();
    let m = manifest_for_download(&bytes, "", "");
    transport.enqueue(200, bytes.clone());

    let mut downloads = PluginProgramDownloads::new(dir.path.join("programs"), transport.clone());
    assert_eq!(downloads.missing("tester", &m), vec!["tool".to_owned()]);
    downloads.fetch("tester", &m, true).expect("fetch succeeds");
    assert!(!downloads.fetching("tester"));
    assert!(downloads.problem("tester").is_none());
    assert!(downloads.missing("tester", &m).is_empty());

    let file = downloads.file("tester", first_run(&m)).expect("file kept");
    assert_eq!(file.file_name().unwrap(), "tool");
    assert_eq!(fs::read(&file).unwrap(), bytes);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(fs::metadata(&file).unwrap().permissions().mode() & 0o111, 0);
    }
    let reqs = transport.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].url, "https://example.com/dl/tool");
}

// parity: PluginProgramDownloadsTests::aTarGzOrZipIsUnpackedAndItsEntryKept
#[test]
fn a_tar_gz_or_zip_is_unpacked_and_its_entry_kept() {
    let dir = TempDir::new("dl-arc");
    let transport = MockDownloadTransport::new();
    let tgz = build_tar_gz("bin/tool", b"tar tool");
    let from_tar = manifest_for_download(&tgz, "tar.gz", "bin/tool");
    transport.enqueue(200, tgz);

    let mut downloads = PluginProgramDownloads::new(dir.path.join("programs"), transport.clone());
    downloads
        .fetch("tester", &from_tar, true)
        .expect("tar.gz unpacks");
    let tar_tool = downloads
        .file("tester", first_run(&from_tar))
        .expect("tar tool kept");
    assert_eq!(fs::read(&tar_tool).unwrap(), b"tar tool");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(
            fs::metadata(&tar_tool).unwrap().permissions().mode() & 0o111,
            0
        );
    }

    let zip = build_stored_zip(&[("app/bin/tool", b"zip tool"), ("app/lib/a.txt", b"a")]);
    let from_zip = manifest_for_download(&zip, "zip", "app/bin/tool");
    transport.enqueue(200, zip);
    downloads
        .fetch("tester", &from_zip, true)
        .expect("zip unpacks");
    let zip_tool = downloads
        .file("tester", first_run(&from_zip))
        .expect("zip tool kept");
    assert_eq!(fs::read(&zip_tool).unwrap(), b"zip tool");
}

// parity: PluginProgramDownloadsTests::aDownloadThatIsntTheNamedFileIsDropped
#[test]
fn a_download_that_isnt_the_named_file_is_dropped() {
    let dir = TempDir::new("dl-sha");
    let transport = MockDownloadTransport::new();
    let m = manifest_for_download(b"the real one", "", "");
    transport.enqueue(200, b"the fake one".to_vec());

    let mut downloads = PluginProgramDownloads::new(dir.path.join("programs"), transport);
    assert!(downloads.fetch("tester", &m, true).is_err());
    assert!(downloads.problem("tester").is_some());
    assert!(downloads.file("tester", first_run(&m)).is_none());
    let kept_entries = fs::read_dir(dir.path.join("programs").join("tester"))
        .unwrap()
        .count();
    assert_eq!(kept_entries, 0);
}

// parity: PluginProgramDownloadsTests::aDownloadLargerThanNamedIsAbortedAndAnHttpErrorFails
#[test]
fn a_download_larger_than_named_is_aborted_and_an_http_error_fails() {
    let dir = TempDir::new("dl-size-http");
    let transport = MockDownloadTransport::new();
    let m = manifest_for_download(b"small", "", "");
    transport.enqueue(200, vec![b'x'; 1000]);
    transport.enqueue(404, Vec::new());

    let mut downloads = PluginProgramDownloads::new(dir.path.join("programs"), transport);
    assert!(downloads.fetch("tester", &m, true).is_err());
    assert!(downloads.problem("tester").is_some());
    assert!(downloads.file("tester", first_run(&m)).is_none());

    assert!(downloads.fetch("tester", &m, true).is_err());
    assert!(downloads.problem("tester").is_some());
    assert!(downloads.file("tester", first_run(&m)).is_none());
}

// parity: PluginProgramDownloadsTests::anArchiveThatBreaksThePathRulesKeepsNothing
#[test]
fn an_archive_that_breaks_the_path_rules_keeps_nothing() {
    let dir = TempDir::new("dl-evil");
    let transport = MockDownloadTransport::new();
    let evil = build_tar_gz("../evil", b"x");
    let m_evil = manifest_for_download(&evil, "tar.gz", "evil");
    transport.enqueue(200, evil);

    let mut downloads = PluginProgramDownloads::new(dir.path.join("programs"), transport.clone());
    assert!(downloads.fetch("tester", &m_evil, true).is_err());
    assert!(downloads.problem("tester").is_some());
    assert!(!dir.path.join("programs").join("evil").exists());
    assert_eq!(
        fs::read_dir(dir.path.join("programs").join("tester"))
            .unwrap()
            .count(),
        0
    );

    let no_entry = build_tar_gz("bin/other", b"x");
    let m_missing = manifest_for_download(&no_entry, "tar.gz", "bin/tool");
    transport.enqueue(200, no_entry);
    assert!(downloads.fetch("tester", &m_missing, true).is_err());
    assert!(downloads.problem("tester").is_some());
    assert!(downloads.file("tester", first_run(&m_missing)).is_none());
}

// parity: PluginProgramDownloadsTests::withTheNetworkSwitchOffNothingIsFetched
#[test]
fn with_the_network_switch_off_nothing_is_fetched() {
    let dir = TempDir::new("dl-off");
    let transport = MockDownloadTransport::new();
    let m = manifest_for_download(b"x", "", "");

    let mut downloads = PluginProgramDownloads::new(dir.path.join("programs"), transport.clone());
    assert!(downloads.fetch("tester", &m, false).is_err());
    assert!(transport.requests.lock().unwrap().is_empty());
    assert!(!downloads.fetching("tester"));
    assert!(downloads.problem("tester").is_some());
}

// parity: PluginProgramDownloadsTests::onlyNamedHashesAndInstalledPluginsAreKept
#[test]
fn only_named_hashes_and_installed_plugins_are_kept() {
    let dir = TempDir::new("dl-gc");
    let transport = MockDownloadTransport::new();
    let bytes = b"tool".to_vec();
    let m = manifest_for_download(&bytes, "", "");
    transport.enqueue(200, bytes);

    let mut downloads = PluginProgramDownloads::new(dir.path.join("programs"), transport);
    downloads.fetch("tester", &m, true).expect("fetch succeeds");
    let stale = dir.path.join("programs").join("tester").join("0123");
    fs::create_dir_all(&stale).unwrap();

    downloads.keep_only("tester", &PluginProgramDownloads::hashes(&m));
    assert!(!stale.exists());
    assert!(downloads.file("tester", first_run(&m)).is_some());

    let kept = BTreeSet::from(["someone-else".to_owned()]);
    downloads.keep_plugins(&kept);
    assert!(!dir.path.join("programs").join("tester").exists());
}

#[test]
fn large_stdin_payload_does_not_deadlock_or_bypass_timeout() {
    let f = ProgramsFixture::new("prog-large-stdin");
    let payload = "x".repeat(160 * 1024);

    let out = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "echo".to_owned(),
                stdin: payload.clone(),
                timeout_ms: Some(5_000),
                ..Default::default()
            },
        )
        .expect("large stdin echoes without deadlock");
    assert_eq!(out.exit_code, 3);
    assert_eq!(out.stdout.len(), payload.len());
    assert_eq!(out.stdout, payload);

    let started = Instant::now();
    let err = f
        .programs
        .run(
            &ProgramsFixture::caller(),
            &ProgramRunRequest {
                program: "sleep".to_owned(),
                stdin: payload,
                timeout_ms: Some(250),
                ..Default::default()
            },
        )
        .expect_err("large stdin to sleeping child still times out");
    assert_eq!(err.reason(), Some("timed_out"));
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "timeout took {:?}",
        started.elapsed()
    );
}

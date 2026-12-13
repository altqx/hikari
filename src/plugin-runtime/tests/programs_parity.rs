mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::TempDir;
use hikari_plugin_protocol::manifest::{
    Confinement, Manifest, Program, ProgramDownload, ProgramRun,
};
use hikari_plugin_runtime::package::this_platform;
use hikari_plugin_runtime::programs::{
    PluginProgramContext, PluginPrograms, ProgramCaller, ProgramEncoding, ProgramEvent,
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

mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::TempDir;
use hikari_plugin_protocol::manifest::{
    Confinement, Manifest, Program, ProgramDownload, ProgramRun,
};
use hikari_plugin_runtime::confinement::ProgramConfinement;
use hikari_plugin_runtime::package::this_platform;
use hikari_plugin_runtime::programs::{
    HandedFile, MAX_EVENT_CHUNK_BYTES, MAX_WAITING_OUTPUT_BYTES, PluginProgramContext,
    PluginPrograms, ProgramCaller, ProgramEncoding, ProgramEvent, ProgramRunRequest,
};
use hikari_seams::{
    ProcessHandle, ProcessStart, SandboxCoverage, SandboxLauncher, SandboxProfile, StartedProcess,
};
use serde_json::{Map, json};

const HELPER_EXE: &str = env!("CARGO_BIN_EXE_hikari-plugin-program-test-helper");

struct TestProcess(Child);

impl ProcessHandle for TestProcess {
    fn id(&self) -> u32 {
        self.0.id()
    }

    fn wait(&mut self) -> io::Result<i32> {
        Ok(self.0.wait()?.code().unwrap_or(-1))
    }

    fn wait_timeout(&mut self, _: Duration) -> io::Result<Option<i32>> {
        Ok(self.0.try_wait()?.map(|s| s.code().unwrap_or(-1)))
    }

    fn kill_tree(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Debug, Default)]
struct RecordingLauncher {
    missing: Mutex<String>,
    started: Mutex<Vec<(SandboxProfile, ProcessStart)>>,
}

impl SandboxLauncher for RecordingLauncher {
    fn system_coverage(&self, _network: bool) -> SandboxCoverage {
        self.coverage(&SandboxProfile::default())
    }

    fn coverage(&self, _profile: &SandboxProfile) -> SandboxCoverage {
        let missing = self.missing.lock().unwrap().clone();
        SandboxCoverage {
            files: missing.is_empty(),
            network: true,
            missing,
        }
    }

    fn start(&self, profile: &SandboxProfile, start: &ProcessStart) -> io::Result<StartedProcess> {
        self.started
            .lock()
            .unwrap()
            .push((profile.clone(), start.clone()));
        let mut child = Command::new(&start.program)
            .args(&start.arguments)
            .env_clear()
            .envs(&start.environment)
            .current_dir(start.working_directory.as_ref().unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        Ok(StartedProcess {
            stdin: Box::new(child.stdin.take().unwrap()),
            stdout: Box::new(child.stdout.take().unwrap()),
            stderr: Box::new(child.stderr.take().unwrap()),
            handle: Box::new(TestProcess(child)),
        })
    }
}

struct ProgramsFixture {
    root: TempDir,
    programs: PluginPrograms,
    log: Arc<Mutex<Vec<String>>>,
    events: Arc<Mutex<Vec<ProgramEvent>>>,
    downloaded: Arc<Mutex<Option<PathBuf>>>,
    launcher: Arc<RecordingLauncher>,
    network_allowed: Arc<AtomicBool>,
    refused: Arc<Mutex<Vec<String>>>,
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
            make_prog("count", &["count"]),
            make_prog("sleep", &["sleep"]),
            Program {
                network: true,
                ..make_prog("online", &["echo"])
            },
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
        let launcher = Arc::new(RecordingLauncher::default());
        let network_allowed = Arc::new(AtomicBool::new(true));
        let network = Arc::clone(&network_allowed);
        let refused = Arc::new(Mutex::new(Vec::new()));
        let refused_cb = Arc::clone(&refused);
        let programs = PluginPrograms::new(
            move |id| (id == "tester").then(|| ctx.clone()),
            move |_, _| dl_cb.lock().unwrap().clone(),
            ProgramConfinement {
                launcher: launcher.clone(),
                network_allowed: Arc::new(move || network.load(Ordering::SeqCst)),
                low_rights_helper: None,
                refused: Arc::new(move |_, why| refused_cb.lock().unwrap().push(why.to_owned())),
            },
            move |_, line| log_cb.lock().unwrap().push(line.to_owned()),
            move |ev| events_cb.lock().unwrap().push(ev),
        );

        Self {
            root,
            programs,
            log,
            events,
            downloaded,
            launcher,
            network_allowed,
            refused,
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

#[test]
fn a_program_that_never_ends_logs_as_it_runs_and_stops_with_its_plugin() {
    let f = ProgramsFixture::new("prog-run-stop");
    let sleep = ProgramRunRequest {
        program: "sleep".to_owned(),
        ..Default::default()
    };
    thread::scope(|scope| {
        let run = scope.spawn(|| f.programs.run(&ProgramsFixture::caller(), &sleep));
        while f.log.lock().unwrap().is_empty() && !run.is_finished() {
            thread::yield_now();
        }
        f.programs.end("tester");
        let refused = run.join().unwrap().unwrap_err();
        assert_eq!(refused.reason(), Some("stopped"));
        assert_eq!(*f.log.lock().unwrap(), ["sleeping"]);
    });
}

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
    let number = proc_id.strip_prefix('p').map(str::parse::<u32>);
    assert!(matches!(number, Some(Ok(_))), "the API refuses {proc_id}");
    let stdout = RefCell::new(String::new());
    let heard = |events: &[ProgramEvent]| -> String {
        for event in events {
            if let ProgramEvent::Output {
                stream: "stdout",
                piece,
                encoding,
                ..
            } = event
            {
                stdout.borrow_mut().push_str(&piece.take(*encoding));
            }
        }
        stdout.borrow().replace("\r\n", "\n")
    };
    f.wait_for_events(|events| heard(events) == "ready> ");
    f.programs
        .send(&ProgramsFixture::caller(), &proc_id, Some("one\n"), false)
        .expect("send line");
    f.wait_for_events(|events| heard(events) == "ready> got one\n");

    f.programs
        .send(&ProgramsFixture::caller(), &proc_id, None, true)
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
        .send(&ProgramsFixture::caller(), &proc_id, Some("x"), false)
        .unwrap_err();
    assert_eq!(after.code(), "not_found");
}

#[test]
fn a_program_waits_for_a_slow_plugin_and_loses_nothing() {
    let f = ProgramsFixture::new("prog-slow-plugin");
    let caller = ProgramsFixture::caller();
    let request = ProgramRunRequest {
        program: "count".to_owned(),
        ..Default::default()
    };
    let process = f.programs.start(&caller, &request).unwrap();
    let waiting = |events: &[ProgramEvent]| -> usize {
        let sizes = events.iter().map(|event| match event {
            ProgramEvent::Output { piece, .. } => piece.size(),
            ProgramEvent::Exited { .. } => 0,
        });
        sizes.sum()
    };
    f.wait_for_events(|events| waiting(events) > MAX_WAITING_OUTPUT_BYTES / 100 * 97);

    let unread = "x".repeat(4 * 1024 * 1024);
    f.programs
        .send(&caller, &process, Some(&unread), false)
        .unwrap();

    let mut wrote = String::new();
    let mut exit = None;
    while exit.is_none() {
        f.wait_for_events(|events| !events.is_empty());
        let events = std::mem::take(&mut *f.events.lock().unwrap());
        assert!(waiting(&events) <= MAX_WAITING_OUTPUT_BYTES);
        assert!(events.len() <= 2 * waiting(&events) / MAX_EVENT_CHUNK_BYTES + 2);
        for event in events {
            assert_eq!(exit, None);
            match event {
                ProgramEvent::Output {
                    piece, encoding, ..
                } => wrote.push_str(&piece.take(encoding)),
                ProgramEvent::Exited { exit_code, .. } => exit = Some(exit_code),
            }
        }
    }
    assert_eq!(exit, Some(0));
    assert_eq!(wrote.lines().count(), 66 * 1024);
    let in_order = |(at, line): (usize, &str)| line.split(' ').next() == Some(&at.to_string());
    assert!(wrote.lines().enumerate().all(in_order));
}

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

#[test]
fn a_program_gets_only_its_own_folders_the_handed_files_and_declared_network() {
    let f = ProgramsFixture::new("prog-profile");
    let run = |program: &str| {
        let handed = |name: &str, writable| HandedFile {
            path: f.root.path.join(name),
            writable,
        };
        f.programs
            .run(
                &ProgramsFixture::caller(),
                &ProgramRunRequest {
                    program: program.to_owned(),
                    files: vec![handed("in.txt", false), handed("out.txt", true)],
                    ..Default::default()
                },
            )
            .expect("runs");
        f.launcher.started.lock().unwrap().pop().unwrap().0
    };

    let offline = run("echo");
    assert_eq!(offline.read_execute, [f.root.path.join("package/bin")]);
    assert_eq!(offline.read, [f.root.path.join("in.txt")]);
    assert_eq!(
        offline.read_write,
        ["data", "cache", "out.txt"].map(|name| f.root.path.join(name))
    );
    assert!(!offline.network);

    let online = run("online");
    assert!(online.network);
    assert_ne!(online.name, offline.name);
    f.network_allowed.store(false, Ordering::SeqCst);
    assert!(!run("online").network);
}

#[test]
fn nothing_starts_where_the_sandbox_cant_apply() {
    let f = ProgramsFixture::new("prog-no-sandbox");
    *f.launcher.missing.lock().unwrap() = "no Landlock".to_owned();
    let request = ProgramRunRequest {
        program: "echo".to_owned(),
        ..Default::default()
    };
    let caller = ProgramsFixture::caller();
    let ran = f.programs.run(&caller, &request).unwrap_err();
    let started = f.programs.start(&caller, &request).unwrap_err();
    let Err(launched) = f.programs.launch("tester", "echo") else {
        panic!("a server started without its sandbox");
    };
    for err in [ran, started, launched] {
        assert_eq!(err.reason(), Some("sandbox"));
    }
    assert!(f.launcher.started.lock().unwrap().is_empty());
    assert_eq!(*f.refused.lock().unwrap(), ["no Landlock"; 3]);
    assert_eq!(f.programs.started("tester"), 0);
}

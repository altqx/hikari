#![forbid(unsafe_code)]

#[cfg(windows)]
use hikari_os_hooks::sandbox::{has_allow_ace_for_sid, set_protected_dacl};
use hikari_os_hooks::{
    ChildSetup, LUA_NODES_PROFILE_NAME, Launcher, Network, Profile, is_for_user_alone,
    keep_for_user_alone, lua_node_sandbox, system_coverage,
};
use hikari_seams::SandboxProfile;
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-sandbox-test-{}-{}-{}",
            std::process::id(),
            n,
            tag
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct SandboxFixture {
    root: TempDir,
}

impl SandboxFixture {
    fn new(tag: &str) -> Self {
        let root = TempDir::new(tag);
        for dir in ["allowed", "readonly", "outside"] {
            fs::create_dir_all(root.join(dir)).expect("create fixture dir");
        }
        for file in [
            "readonly/note.txt",
            "outside/secret.txt",
            "allowed/mine.txt",
        ] {
            fs::write(root.join(file), b"x").expect("write fixture file");
        }
        Self { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn probe_exe() -> PathBuf {
        PathBuf::from(env!("CARGO_BIN_EXE_hikari-os-hooks-test-helper"))
    }

    fn profile(&self, network: Network) -> Profile {
        let probe_dir = Self::probe_exe()
            .parent()
            .expect("probe binary has parent dir")
            .to_path_buf();
        Profile {
            name: "HikariSub.Test.Sandbox".to_owned(),
            read_execute: vec![probe_dir],
            read: vec![self.path("readonly")],
            read_write: vec![self.path("allowed")],
            network,
            low_rights_helper: None,
        }
    }

    #[cfg(windows)]
    fn low_rights(&self) -> Profile {
        let mut p = self.profile(Network::Any);
        p.low_rights_helper = Some(PathBuf::from(env!("CARGO_BIN_EXE_hikarisub-confine")));
        p
    }

    fn run_probe(&self, launcher: Launcher, actions: &[&str]) -> (Vec<String>, String) {
        let output = probe_output(launcher, &Self::probe_exe(), actions);
        let ending = format!(
            "\nexit code 0x{:x}, stderr: {}",
            output.exit_code, output.stderr
        );
        let lines = output
            .stdout
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        (lines, ending)
    }
}

struct ProbeOutput {
    exit_code: u32,
    stdout: String,
    stderr: String,
}

fn probe_args(actions: &[&str]) -> Vec<OsString> {
    std::iter::once("sandbox-probe")
        .chain(actions.iter().copied())
        .map(OsString::from)
        .collect()
}

fn probe_setup() -> ChildSetup {
    let needed_by_windows = ["SystemRoot", "LOCALAPPDATA"];
    ChildSetup {
        environment: needed_by_windows
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), std::env::var(name).ok()?)))
            .collect(),
        working_directory: None,
    }
}

fn read_text(mut pipe: fs::File) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).replace('\r', "")
    })
}

fn probe_output(launcher: Launcher, program: &Path, actions: &[&str]) -> ProbeOutput {
    let mut child = launcher
        .start_piped(program, &probe_args(actions), &probe_setup())
        .expect("start sandbox probe");
    drop(child.stdin.take());
    let stdout = read_text(child.stdout.take().expect("stdout"));
    let stderr = read_text(child.stderr.take().expect("stderr"));
    let code = child.wait_timeout(Duration::from_secs(20)).expect("wait");
    child.kill_tree();
    ProbeOutput {
        exit_code: code.expect("sandbox probe finished within timeout") as u32,
        stdout: stdout.join().expect("read stdout"),
        stderr: stderr.join().expect("read stderr"),
    }
}

fn line_ok(lines: &[String], action: &str) -> bool {
    let want = format!("{action}: ok");
    lines.iter().any(|l| l == &want)
}

fn line_denied(lines: &[String], action: &str) -> bool {
    let prefix = format!("{action}: denied ");
    lines.iter().any(|l| l.starts_with(&prefix))
}

#[test]
fn the_systems_coverage_is_what_a_launcher_gets() {
    let fx = SandboxFixture::new("coverage");
    for network in [Network::None, Network::Any] {
        let launcher = Launcher::new(fx.profile(network));
        let sys = system_coverage(network);
        assert_eq!(sys.files, launcher.coverage().files);
        assert_eq!(sys.network, launcher.coverage().network);
        assert_eq!(sys.missing, launcher.coverage().missing);
    }
}

#[test]
fn files_outside_the_profile_are_refused() {
    let fx = SandboxFixture::new("files");
    let launcher = Launcher::new(fx.profile(Network::None));
    if !launcher.coverage().files {
        return;
    }
    let missing = launcher.coverage().missing.clone();
    let secret = fx.path("outside/secret.txt").to_string_lossy().into_owned();
    let note = fx.path("readonly/note.txt").to_string_lossy().into_owned();
    let fresh = fx.path("readonly/new.txt").to_string_lossy().into_owned();
    let mine = fx.path("allowed/mine.txt").to_string_lossy().into_owned();
    let made = fx.path("allowed/made.txt").to_string_lossy().into_owned();

    let (lines, ending) = fx.run_probe(
        launcher,
        &[
            "read", &secret, "read", &note, "write", &fresh, "read", &mine, "write", &made,
        ],
    );
    let report = format!("{}\n{missing}{ending}", lines.join("\n"));
    assert_eq!(lines.len(), 5, "{report}");
    assert!(line_denied(&lines, &format!("read {secret}")), "{report}");
    assert!(line_ok(&lines, &format!("read {note}")), "{report}");
    assert!(line_denied(&lines, &format!("write {fresh}")), "{report}");
    assert!(line_ok(&lines, &format!("read {mine}")), "{report}");
    assert!(line_ok(&lines, &format!("write {made}")), "{report}");
}

#[test]
fn no_network_reaches_no_server() {
    let fx = SandboxFixture::new("no-net");
    let server = TcpListener::bind("127.0.0.1:0").expect("bind loopback tcp");
    let port = server
        .local_addr()
        .expect("tcp local addr")
        .port()
        .to_string();
    let launcher = Launcher::new(fx.profile(Network::None));
    assert!(
        launcher.coverage().network,
        "{}",
        launcher.coverage().missing
    );

    #[cfg(unix)]
    let (lines, ending) = {
        let bus_path = fx.path("outside/bus");
        let _bus = UnixListener::bind(&bus_path).expect("bind unix socket");
        let bus_str = bus_path.to_string_lossy().into_owned();
        fx.run_probe(
            launcher,
            &["tcp", "127.0.0.1", &port, "unix", &bus_str, "uring"],
        )
    };
    #[cfg(windows)]
    let (lines, ending) = fx.run_probe(launcher, &["tcp", "127.0.0.1", &port]);

    let report = format!("{}{}", lines.join("\n"), ending);
    assert!(line_denied(&lines, "tcp"), "{report}");
    #[cfg(unix)]
    {
        assert!(line_denied(&lines, "unix"), "{report}");
        assert!(line_denied(&lines, "uring"), "{report}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_profile_with_the_network_reaches_a_server_but_no_unix_socket() {
    let fx = SandboxFixture::new("net");
    let server = TcpListener::bind("127.0.0.1:0").expect("bind loopback tcp");
    let port = server.local_addr().expect("tcp addr").port().to_string();
    let launcher = Launcher::new(fx.profile(Network::Any));
    assert!(
        launcher.coverage().network,
        "{}",
        launcher.coverage().missing
    );
    let bus_path = fx.path("outside/bus");
    let _bus = UnixListener::bind(&bus_path).expect("bind unix socket");
    let bus = bus_path.to_string_lossy().into_owned();
    let (lines, ending) = fx.run_probe(
        launcher,
        &["tcp", "127.0.0.1", &port, "unix", &bus, "uring", "userns"],
    );
    let report = format!("{}{}", lines.join("\n"), ending);
    assert!(line_ok(&lines, "tcp"), "{report}");
    for refused in ["unix", "uring", "userns"] {
        assert!(line_denied(&lines, refused), "{refused}: {report}");
    }
}

fn note_skipped(test: &str, why: &str) {
    let line = format!("SKIPPED {test}: this machine can't enforce the sandbox: {why}\n");
    eprint!("{line}");
    if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        let _ = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(summary)
            .and_then(|mut file| file.write_all(line.as_bytes()));
    }
}

#[test]
fn a_piped_child_is_confined_and_gets_only_its_own_environment_and_folder() {
    let fx = SandboxFixture::new("piped");
    let coverage = system_coverage(Network::None);
    if !coverage.complete() {
        return note_skipped("a_piped_child", &coverage.missing);
    }
    let server = TcpListener::bind("127.0.0.1:0").expect("bind loopback tcp");
    let port = server.local_addr().expect("tcp addr").port().to_string();
    let secret = fx.path("outside/secret.txt").to_string_lossy().into_owned();
    let made = fx.path("allowed/made.txt").to_string_lossy().into_owned();
    let args = probe_args(&[
        "stdin",
        "cwd",
        "env",
        "HIKARI_GIVEN",
        "env",
        "CARGO_MANIFEST_DIR",
        "read",
        &secret,
        "write",
        &made,
        "tcp",
        "127.0.0.1",
        &port,
    ]);
    let mut setup = probe_setup();
    setup
        .environment
        .insert("HIKARI_GIVEN".to_owned(), "yes".to_owned());
    setup.working_directory = Some(fx.path("allowed"));
    assert!(std::env::var("CARGO_MANIFEST_DIR").is_ok());

    let mut child = Launcher::new(fx.profile(Network::None))
        .start_piped(&SandboxFixture::probe_exe(), &args, &setup)
        .expect("start piped probe");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(b"over the pipe\n").expect("write stdin");
    drop(stdin);
    let mut text = String::new();
    let mut stdout = child.stdout.take().expect("stdout");
    stdout.read_to_string(&mut text).expect("read stdout");
    let code = child.wait_timeout(Duration::from_secs(20)).expect("wait");
    child.kill_tree();

    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let report = format!("{text}\nexit {code:?}");
    assert_eq!(code, Some(0), "{report}");
    assert!(
        lines.contains(&"stdin over the pipe".to_owned()),
        "{report}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("cwd ") && l.ends_with("allowed")),
        "{report}"
    );
    assert!(
        lines.contains(&"env HIKARI_GIVEN=Some(\"yes\")".to_owned()),
        "{report}"
    );
    assert!(
        lines.contains(&"env CARGO_MANIFEST_DIR=None".to_owned()),
        "{report}"
    );
    assert!(line_denied(&lines, &format!("read {secret}")), "{report}");
    assert!(line_ok(&lines, &format!("write {made}")), "{report}");
    assert!(line_denied(&lines, "tcp"), "{report}");
}

#[cfg(windows)]
#[test]
fn only_processes_it_started_run_in_its_jobs() {
    let fx = SandboxFixture::new("win-jobs");
    let mut child = Launcher::new(fx.profile(Network::None))
        .start_piped(
            &SandboxFixture::probe_exe(),
            &probe_args(&["sleep", "60"]),
            &probe_setup(),
        )
        .expect("start sleeping probe");
    assert!(!child.runs(std::process::id()));
    assert!(child.runs(child.id()));
    let other = Launcher::new(fx.profile(Network::None));
    assert!(!other.runs(child.id()));
    child.kill_tree();
    assert!(
        child
            .wait_timeout(Duration::from_secs(5))
            .expect("wait after kill_tree")
            .is_some()
    );
}

#[cfg(windows)]
#[test]
fn a_folder_every_app_container_can_already_read_gets_no_ace_of_its_own() {
    let fx = SandboxFixture::new("win-ace-read");
    let packages = fx.path("packages");
    fs::create_dir_all(&packages).expect("create packages");
    assert!(set_protected_dacl(
        &packages,
        "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)(A;OICI;GRGX;;;AC)"
    ));
    let mut p = fx.profile(Network::None);
    p.read_execute.push(packages.clone());
    let launcher = Launcher::new(p);
    let sid = launcher.container_sid().expect("container sid").to_owned();
    assert!(
        launcher.coverage().missing.is_empty(),
        "{}",
        launcher.coverage().missing
    );
    assert!(!has_allow_ace_for_sid(&packages, &sid));
}

#[cfg(windows)]
#[test]
fn a_low_rights_process_reads_the_users_files_but_writes_only_its_own_folders() {
    let fx = SandboxFixture::new("win-low-rw");
    let launcher = Launcher::new(fx.low_rights());
    assert!(
        launcher.coverage().missing.is_empty(),
        "{}",
        launcher.coverage().missing
    );
    assert!(launcher.container_sid().is_none());
    let secret = fx.path("outside/secret.txt").to_string_lossy().into_owned();
    let mine = fx.path("allowed/new.txt").to_string_lossy().into_owned();
    let elsewhere = fx.path("outside/new.txt").to_string_lossy().into_owned();
    let (lines, ending) = fx.run_probe(
        launcher,
        &[
            "low", "desktop", "read", &secret, "write", &mine, "write", &elsewhere,
        ],
    );
    let said = format!("{}{}", lines.join("\n"), ending);
    assert!(line_ok(&lines, "low"), "{said}");
    assert!(line_ok(&lines, "desktop"), "{said}");
    assert!(line_ok(&lines, &format!("read {secret}")), "{said}");
    assert!(line_ok(&lines, &format!("write {mine}")), "{said}");
    assert!(line_denied(&lines, &format!("write {elsewhere}")), "{said}");
}

#[cfg(windows)]
#[test]
fn a_folder_given_to_the_user_alone_is_closed_to_low_rights() {
    let fx = SandboxFixture::new("win-low-secret");
    let secrets = fx.path("secrets");
    fs::create_dir_all(&secrets).expect("create secrets");
    assert!(keep_for_user_alone(&secrets));
    let token = secrets.join("token");
    fs::write(&token, b"secret").expect("write token");
    let token_str = token.to_string_lossy().into_owned();
    let launcher = Launcher::new(fx.low_rights());
    let (lines, ending) = fx.run_probe(launcher, &["read", &token_str]);
    assert!(
        line_denied(&lines, &format!("read {token_str}")),
        "{}{}",
        lines.join("\n"),
        ending
    );
}

#[test]
fn a_folder_given_to_the_user_alone_keeps_everyone_else_out() {
    let root = TempDir::new("user-alone");
    let folder = root.join("secret");
    fs::create_dir(&folder).expect("create secret folder");
    #[cfg(unix)]
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).expect("chmod 755");
    assert!(!is_for_user_alone(&folder));
    assert!(keep_for_user_alone(&folder));
    assert!(is_for_user_alone(&folder));
    assert!(!is_for_user_alone(&root.join("missing")));
    #[cfg(windows)]
    {
        let file = folder.join("token");
        fs::write(&file, b"t").expect("write token");
        assert!(is_for_user_alone(&file));
    }
}

#[test]
fn lua_nodes_reach_only_the_helpers_own_folder_and_no_network() {
    let dir = TempDir::new("lua-node-profile");
    let profile = lua_node_sandbox(&dir.join("hikari-lua-helper")).profile;
    let expected = SandboxProfile {
        name: LUA_NODES_PROFILE_NAME.to_owned(),
        read_execute: vec![std::path::absolute(&dir.path).unwrap()],
        ..SandboxProfile::default()
    };
    assert_eq!(profile, expected);
    assert!(!profile.network);
}

#[cfg(windows)]
#[test]
fn a_lua_node_run_in_a_per_user_install_leaves_the_bridge_there_loadable_for_low_rights_agents() {
    let install = TempDir::new("lua-node-install");
    let helper = install.join("hikari-lua-helper.exe");
    let bridge = install.join("hikarisub-mcp-bridge.exe");
    let probe = SandboxFixture::probe_exe();
    for copy in [&helper, &bridge] {
        fs::copy(&probe, copy).expect("copy probe binary");
    }
    let run = |launcher: Launcher, program: &Path| -> String {
        let output = probe_output(launcher, program, &["low"]);
        format!(
            "{}{}\nexit code 0x{:x}",
            output.stdout, output.stderr, output.exit_code
        )
    };
    {
        let lua = Launcher::new(Profile::from(&lua_node_sandbox(&helper).profile));
        assert!(
            lua.coverage().missing.is_empty(),
            "{}",
            lua.coverage().missing
        );
        let said = run(lua, &helper);
        assert!(said.starts_with("low: "), "{said}");
    }
    let agent = Launcher::new(Profile {
        name: "HikariSub.AI.Acp".to_owned(),
        read_execute: vec![install.path.clone()],
        low_rights_helper: Some(PathBuf::from(env!("CARGO_BIN_EXE_hikarisub-confine"))),
        ..Profile::default()
    });
    assert!(
        agent.coverage().missing.is_empty(),
        "{}",
        agent.coverage().missing
    );
    let said = run(agent, &bridge);
    assert!(said.starts_with("low: ok"), "{said}");
}

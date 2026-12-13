#![forbid(unsafe_code)]

#[cfg(unix)]
use hikari_os_hooks::ShortBusSocket;
#[cfg(windows)]
use hikari_os_hooks::sandbox::{
    grant_allow_ace_for_sid, has_allow_ace_for_sid, set_protected_dacl,
};
use hikari_os_hooks::{
    Launcher, Network, OwnProfile, Profile, is_for_user_alone, keep_for_user_alone,
    own_profile_names, system_coverage,
};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::net::TcpListener;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::net::UnixListener;
#[cfg(windows)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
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

    fn run_probe(&self, launcher: &mut Launcher, actions: &[&str]) -> (Vec<String>, String) {
        let mut args = Vec::with_capacity(actions.len() + 1);
        args.push(OsString::from("sandbox-probe"));
        for a in actions {
            args.push(OsString::from(*a));
        }
        let child = launcher
            .spawn(&Self::probe_exe(), &args)
            .expect("spawn sandbox probe");
        let output = child
            .wait_with_output(Duration::from_secs(20))
            .expect("sandbox probe finished within timeout");
        let ending = format!(
            "\nexit code 0x{:x}, stderr: {}",
            output.exit_code as u32,
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout).replace('\r', "");
        let lines = stdout
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        (lines, ending)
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

#[cfg(windows)]
fn native_str(path: &Path) -> String {
    std::path::absolute(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .replace('/', "\\")
}

// parity: Sandbox.TheSystemsCoverageIsWhatALauncherGets
#[test]
fn the_systems_coverage_is_what_a_launcher_gets() {
    let fx = SandboxFixture::new("coverage");
    for network in [Network::None, Network::Any] {
        let launcher = Launcher::new(Some(fx.profile(network)));
        let sys = system_coverage(network);
        assert_eq!(sys.files, launcher.coverage().files);
        assert_eq!(sys.network, launcher.coverage().network);
        assert_eq!(sys.missing, launcher.coverage().missing);
    }
}

// parity: Sandbox.FilesOutsideTheProfileAreRefused
#[test]
fn files_outside_the_profile_are_refused() {
    let fx = SandboxFixture::new("files");
    let mut launcher = Launcher::new(Some(fx.profile(Network::None)));
    if !launcher.coverage().files {
        return;
    }
    let secret = fx.path("outside/secret.txt").to_string_lossy().into_owned();
    let note = fx.path("readonly/note.txt").to_string_lossy().into_owned();
    let fresh = fx.path("readonly/new.txt").to_string_lossy().into_owned();
    let mine = fx.path("allowed/mine.txt").to_string_lossy().into_owned();
    let made = fx.path("allowed/made.txt").to_string_lossy().into_owned();

    let (lines, ending) = fx.run_probe(
        &mut launcher,
        &[
            "read", &secret, "read", &note, "write", &fresh, "read", &mine, "write", &made,
        ],
    );
    let report = format!(
        "{}\n{}{}",
        lines.join("\n"),
        launcher.coverage().missing,
        ending
    );
    assert_eq!(lines.len(), 5, "{report}");
    assert!(line_denied(&lines, &format!("read {secret}")), "{report}");
    assert!(line_ok(&lines, &format!("read {note}")), "{report}");
    assert!(line_denied(&lines, &format!("write {fresh}")), "{report}");
    assert!(line_ok(&lines, &format!("read {mine}")), "{report}");
    assert!(line_ok(&lines, &format!("write {made}")), "{report}");
}

// parity: Sandbox.ChildrenStayConfined
#[test]
fn children_stay_confined() {
    let fx = SandboxFixture::new("children");
    let mut launcher = Launcher::new(Some(fx.profile(Network::None)));
    if !launcher.coverage().files {
        return;
    }
    let secret = fx.path("outside/secret.txt").to_string_lossy().into_owned();
    let (lines, ending) = fx.run_probe(&mut launcher, &["spawn", "read", &secret]);
    let report = format!("{}{}", lines.join("\n"), ending);
    assert_eq!(lines.len(), 1, "{report}");
    assert!(line_denied(&lines, &format!("read {secret}")), "{report}");
}

// parity: Sandbox.NoNetworkReachesNoServer
#[test]
fn no_network_reaches_no_server() {
    let fx = SandboxFixture::new("no-net");
    let server = TcpListener::bind("127.0.0.1:0").expect("bind loopback tcp");
    let port = server
        .local_addr()
        .expect("tcp local addr")
        .port()
        .to_string();
    let mut launcher = Launcher::new(Some(fx.profile(Network::None)));
    assert!(
        launcher.coverage().network,
        "{}",
        launcher.coverage().missing
    );

    #[cfg(unix)]
    let (lines, ending) = {
        let bus_path = ShortBusSocket::new(&fx.path("outside/bus")).expect("short bus path");
        let _bus = UnixListener::bind(bus_path.path()).expect("bind unix socket");
        let bus_str = bus_path.path().to_string_lossy().into_owned();
        fx.run_probe(
            &mut launcher,
            &["tcp", "127.0.0.1", &port, "unix", &bus_str, "uring"],
        )
    };
    #[cfg(windows)]
    let (lines, ending) = fx.run_probe(&mut launcher, &["tcp", "127.0.0.1", &port]);

    let report = format!("{}{}", lines.join("\n"), ending);
    assert!(line_denied(&lines, "tcp"), "{report}");
    #[cfg(unix)]
    {
        assert!(line_denied(&lines, "unix"), "{report}");
        assert!(line_denied(&lines, "uring"), "{report}");
    }
}

// parity: Sandbox.AnyNetworkReachesTheNetwork
#[cfg(target_os = "linux")]
#[test]
fn any_network_reaches_the_network() {
    let fx = SandboxFixture::new("any-net");
    let server = TcpListener::bind("127.0.0.1:0").expect("bind loopback tcp");
    let port = server
        .local_addr()
        .expect("tcp local addr")
        .port()
        .to_string();
    let bus_path = ShortBusSocket::new(&fx.path("outside/bus")).expect("short bus path");
    let _bus = UnixListener::bind(bus_path.path()).expect("bind unix socket");
    let bus_str = bus_path.path().to_string_lossy().into_owned();

    let mut launcher = Launcher::new(Some(fx.profile(Network::Any)));
    assert!(
        launcher.coverage().network,
        "{}",
        launcher.coverage().missing
    );
    let (lines, ending) = fx.run_probe(
        &mut launcher,
        &["tcp", "127.0.0.1", &port, "unix", &bus_str],
    );
    let report = format!("{}{}", lines.join("\n"), ending);
    assert!(line_ok(&lines, "tcp"), "{report}");
    assert!(line_denied(&lines, "unix"), "{report}");
}

// parity: Sandbox.LongBusPathFallsBackToAShortSocketPath
#[cfg(target_os = "linux")]
#[test]
fn long_bus_path_falls_back_to_a_short_socket_path() {
    let fx = SandboxFixture::new("long-bus");
    let too_long = fx.path("outside").join("a".repeat(120)).join("bus");
    assert!(!ShortBusSocket::fits_unix_path(&too_long));
    let created_dir: PathBuf;
    {
        let bus_path = ShortBusSocket::new(&too_long).expect("fallback short socket path");
        assert!(
            ShortBusSocket::fits_unix_path(bus_path.path()),
            "{}",
            bus_path.path().display()
        );
        created_dir = bus_path
            .path()
            .parent()
            .expect("fallback dir")
            .to_path_buf();
        let _bus = UnixListener::bind(bus_path.path()).expect("bind fallback unix socket");
    }
    assert!(!created_dir.exists());
}

// parity: Sandbox.NoNewNamespaces
#[cfg(target_os = "linux")]
#[test]
fn no_new_namespaces() {
    let fx = SandboxFixture::new("userns");
    let mut launcher = Launcher::new(Some(fx.profile(Network::Any)));
    assert!(
        launcher.coverage().network,
        "{}",
        launcher.coverage().missing
    );
    let (lines, ending) = fx.run_probe(&mut launcher, &["userns"]);
    let report = format!("{}{}", lines.join("\n"), ending);
    assert!(line_denied(&lines, "userns"), "{report}");
}

// parity: Sandbox.AnAgentWithTheNetworkStillReachesNothingOnLoopback
#[cfg(windows)]
#[test]
fn an_agent_with_the_network_still_reaches_nothing_on_loopback() {
    let fx = SandboxFixture::new("win-loopback");
    let server = TcpListener::bind("127.0.0.1:0").expect("bind loopback tcp");
    let port = server
        .local_addr()
        .expect("tcp local addr")
        .port()
        .to_string();
    let mut launcher = Launcher::new(Some(fx.profile(Network::Any)));
    assert!(
        launcher.container_sid().is_some(),
        "{}",
        launcher.coverage().missing
    );
    let (lines, ending) = fx.run_probe(&mut launcher, &["tcp", "127.0.0.1", &port]);
    let report = format!("{}{}", lines.join("\n"), ending);
    assert!(line_denied(&lines, "tcp"), "{report}");
}

// parity: Sandbox.OnlyProcessesItStartedRunInItsJobs
#[cfg(windows)]
#[test]
fn only_processes_it_started_run_in_its_jobs() {
    let fx = SandboxFixture::new("win-jobs");
    let mut launcher = Launcher::new(Some(fx.profile(Network::None)));
    assert!(!launcher.runs(std::process::id()));
    let mut child = launcher
        .spawn(
            &SandboxFixture::probe_exe(),
            &[
                OsString::from("sandbox-probe"),
                OsString::from("sleep"),
                OsString::from("60"),
            ],
        )
        .expect("spawn sleeping probe");
    assert!(launcher.runs(child.id()));
    let other = Launcher::new(Some(fx.profile(Network::None)));
    assert!(!other.runs(child.id()));
    launcher.kill_tree();
    assert!(
        child
            .wait_timeout(Duration::from_secs(5))
            .expect("wait after kill_tree")
            .is_some()
    );
}

// parity: Sandbox.KillTreeEndsTheChildrenToo
#[cfg(windows)]
#[test]
fn kill_tree_ends_the_children_too() {
    let fx = SandboxFixture::new("win-killtree");
    let mut launcher = Launcher::new(Some(fx.profile(Network::None)));
    let mut child = launcher
        .spawn(
            &SandboxFixture::probe_exe(),
            &[
                OsString::from("sandbox-probe"),
                OsString::from("spawn"),
                OsString::from("sleep"),
                OsString::from("60"),
            ],
        )
        .expect("spawn nested sleeping probe");
    launcher.kill_tree();
    assert!(
        child
            .wait_timeout(Duration::from_secs(5))
            .expect("wait after kill_tree")
            .is_some()
    );
}

// parity: Sandbox.AFolderEveryAppContainerCanAlreadyReadGetsNoAceOfItsOwn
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
    let launcher = Launcher::new(Some(p));
    let sid = launcher.container_sid().expect("container sid").to_owned();
    assert!(
        launcher.coverage().missing.is_empty(),
        "{}",
        launcher.coverage().missing
    );
    assert!(!has_allow_ace_for_sid(&packages, &sid));
}

// parity: Sandbox.AFolderEveryAppContainerCanWriteStillGetsTheContainersOwnAce
#[cfg(windows)]
#[test]
fn a_folder_every_app_container_can_write_still_gets_the_containers_own_ace() {
    let fx = SandboxFixture::new("win-ace-write");
    let shared = fx.path("shared");
    fs::create_dir_all(&shared).expect("create shared");
    assert!(set_protected_dacl(
        &shared,
        "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)(A;OICI;FA;;;AC)"
    ));
    let mut p = fx.profile(Network::None);
    p.read_write.push(shared.clone());
    let launcher = Launcher::new(Some(p));
    let sid = launcher.container_sid().expect("container sid").to_owned();
    assert!(
        launcher.coverage().missing.is_empty(),
        "{}",
        launcher.coverage().missing
    );
    assert!(has_allow_ace_for_sid(&shared, &sid));
}

// parity: Sandbox.AFolderTheContainerCantReachGetsItsAce
#[cfg(windows)]
#[test]
fn a_folder_the_container_cant_reach_gets_its_ace() {
    let fx = SandboxFixture::new("win-ace-reach");
    let launcher = Launcher::new(Some(fx.profile(Network::None)));
    let sid = launcher.container_sid().expect("container sid").to_owned();
    assert!(
        launcher.coverage().missing.is_empty(),
        "{}",
        launcher.coverage().missing
    );
    assert!(has_allow_ace_for_sid(&fx.path("readonly"), &sid));
    assert!(has_allow_ace_for_sid(&fx.path("allowed"), &sid));
}

// parity: Sandbox.AFolderTheUserCantChangeIsReportedAsRefused
#[cfg(windows)]
#[test]
fn a_folder_the_user_cant_change_is_reported_as_refused() {
    let fx = SandboxFixture::new("win-ace-refused");
    let locked = fx.path("locked");
    fs::create_dir_all(&locked).expect("create locked");
    assert!(set_protected_dacl(
        &locked,
        "D:P(A;OICI;GRGX;;;OW)(A;OICI;GRGX;;;WD)"
    ));
    let mut p = fx.profile(Network::None);
    p.read_execute.push(locked.clone());
    let launcher = Launcher::new(Some(p));
    let sid = launcher.container_sid().expect("container sid").to_owned();
    let missing = launcher.coverage().missing.clone();
    let locked_native = native_str(&locked);
    let readonly_native = native_str(&fx.path("readonly"));
    assert!(missing.contains(&locked_native), "{missing}");
    assert!(
        missing.contains("can't change its permissions"),
        "{missing}"
    );
    assert!(!missing.contains(&readonly_native), "{missing}");
    assert!(!has_allow_ace_for_sid(&locked, &sid));
    let _ = keep_for_user_alone(&locked);
}

// parity: Sandbox.HikariSubsOwnCodeOpensToEveryAppContainerRatherThanToOne
#[cfg(windows)]
#[test]
fn hikarisubs_own_code_opens_to_every_app_container_rather_than_to_one() {
    let fx = SandboxFixture::new("win-own-code");
    let runtime = fx.path("runtime");
    fs::create_dir_all(&runtime).expect("create runtime");
    let mut p = fx.profile(Network::None);
    p.read_execute.push(runtime.clone());
    let launcher = Launcher::new(Some(p));
    let sid = launcher.container_sid().expect("container sid").to_owned();
    assert!(has_allow_ace_for_sid(&runtime, "S-1-15-2-1"));
    assert!(!has_allow_ace_for_sid(&runtime, &sid));
}

// parity: Sandbox.ALowRightsProcessReadsTheUsersFilesButWritesOnlyItsOwnFolders
#[cfg(windows)]
#[test]
fn a_low_rights_process_reads_the_users_files_but_writes_only_its_own_folders() {
    let fx = SandboxFixture::new("win-low-rw");
    let mut launcher = Launcher::new(Some(fx.low_rights()));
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
        &mut launcher,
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

// parity: Sandbox.ALowRightsProcessesFoldersCloseToLowRightsOnceItsLauncherEnds
#[cfg(windows)]
#[test]
fn a_low_rights_processes_folders_close_to_low_rights_once_its_launcher_ends() {
    let fx = SandboxFixture::new("win-low-close");
    let mine = fx.path("allowed/mine.txt").to_string_lossy().into_owned();
    {
        let mut launcher = Launcher::new(Some(fx.low_rights()));
        let (lines, ending) = fx.run_probe(&mut launcher, &["read", &mine]);
        assert!(
            line_ok(&lines, &format!("read {mine}")),
            "{}{}",
            lines.join("\n"),
            ending
        );
    }
    let mut other = fx.low_rights();
    other.read_write = vec![fx.path("readonly")];
    let mut launcher = Launcher::new(Some(other));
    let (lines, ending) = fx.run_probe(&mut launcher, &["read", &mine]);
    assert!(
        line_denied(&lines, &format!("read {mine}")),
        "{}{}",
        lines.join("\n"),
        ending
    );
}

// parity: Sandbox.AFolderGivenToTheUserAloneIsClosedToLowRights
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
    let mut launcher = Launcher::new(Some(fx.low_rights()));
    let (lines, ending) = fx.run_probe(&mut launcher, &["read", &token_str]);
    assert!(
        line_denied(&lines, &format!("read {token_str}")),
        "{}{}",
        lines.join("\n"),
        ending
    );
}

// parity: Sandbox.KillTreeEndsALowRightsProcessAndItsChildren
#[cfg(windows)]
#[test]
fn kill_tree_ends_a_low_rights_process_and_its_children() {
    let fx = SandboxFixture::new("win-low-kill");
    let mut launcher = Launcher::new(Some(fx.low_rights()));
    let mut child = launcher
        .spawn(
            &SandboxFixture::probe_exe(),
            &[
                OsString::from("sandbox-probe"),
                OsString::from("spawn"),
                OsString::from("sleep"),
                OsString::from("60"),
            ],
        )
        .expect("spawn low-rights nested sleep");
    assert!(launcher.runs(child.id()));
    launcher.kill_tree();
    assert!(
        child
            .wait_timeout(Duration::from_secs(5))
            .expect("wait after kill_tree")
            .is_some()
    );
}

// parity: Sandbox.WithoutItsHelperALowRightsProcessDoesntStartAtAll
#[cfg(windows)]
#[test]
fn without_its_helper_a_low_rights_process_doesnt_start_at_all() {
    let fx = SandboxFixture::new("win-no-helper");
    let mut p = fx.low_rights();
    p.low_rights_helper = Some(fx.path("missing/hikarisub-confine.exe"));
    let mut launcher = Launcher::new(Some(p));
    assert!(
        launcher
            .coverage()
            .missing
            .contains("low-rights helper is missing"),
        "{}",
        launcher.coverage().missing
    );
    let spawned = launcher.spawn(
        &SandboxFixture::probe_exe(),
        &[OsString::from("sandbox-probe"), OsString::from("low")],
    );
    assert!(spawned.is_err());
}

// parity: Sandbox.AHelperThatCantStartTheCommandSaysWhyAndStartsNothing
#[cfg(windows)]
#[test]
fn a_helper_that_cant_start_the_command_says_why_and_starts_nothing() {
    let fx = SandboxFixture::new("win-bad-cmd");
    let mut launcher = Launcher::new(Some(fx.low_rights()));
    let child = launcher
        .spawn(&fx.path("outside/missing.exe"), &[])
        .expect("confine helper starts");
    let out = child
        .wait_with_output(Duration::from_secs(10))
        .expect("confine helper exits");
    assert_eq!(out.exit_code, 0x4846);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("hikarisub-confine: starting the command failed"),
        "{stderr}"
    );
}

// parity: UserAlone.AFolderGivenToTheUserAloneKeepsEveryoneElseOut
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

// parity: UserAlone.AFolderEveryAppContainerCanOpenIsNotTheUsersAlone
#[cfg(windows)]
#[test]
fn a_folder_every_app_container_can_open_is_not_the_users_alone() {
    const FILE_GENERIC_READ_EXECUTE: u32 = 0x0012_00A9;
    for packages in ["S-1-15-2-1", "S-1-15-2-2"] {
        let root = TempDir::new("user-alone-ac");
        let folder = root.join("secret");
        fs::create_dir(&folder).expect("create secret folder");
        assert!(keep_for_user_alone(&folder));
        assert!(grant_allow_ace_for_sid(
            &folder,
            packages,
            FILE_GENERIC_READ_EXECUTE
        ));
        assert!(!is_for_user_alone(&folder));
        assert!(keep_for_user_alone(&folder));
        assert!(is_for_user_alone(&folder));
    }
}

// parity: UserAlone.OnlyHikariSubsOwnContainersKeepAFolderTheUsersAlone
#[cfg(windows)]
#[test]
fn only_hikarisubs_own_containers_keep_a_folder_the_users_alone() {
    let root = TempDir::new("user-alone-own");
    let own = root.join("own");
    let other = root.join("other");
    for folder in [&own, &other] {
        fs::create_dir(folder).expect("create folder");
        assert!(keep_for_user_alone(folder));
    }
    let codex = Launcher::new(Some(Profile {
        name: "HikariSub.AI.Codex".to_owned(),
        read_write: vec![own.clone()],
        ..Profile::default()
    }));
    let stranger = Launcher::new(Some(Profile {
        name: "HikariSub.Test.Stranger".to_owned(),
        read_write: vec![other.clone()],
        ..Profile::default()
    }));
    assert!(
        has_allow_ace_for_sid(&own, codex.container_sid().expect("codex sid")),
        "{}",
        codex.coverage().missing
    );
    assert!(
        has_allow_ace_for_sid(&other, stranger.container_sid().expect("stranger sid")),
        "{}",
        stranger.coverage().missing
    );
    assert!(is_for_user_alone(&own));
    assert!(!is_for_user_alone(&other));
}

// parity: OwnProfiles.EveryFixedProfileHasItsOwnValidName
#[test]
fn every_fixed_profile_has_its_own_valid_name() {
    let names = own_profile_names();
    assert_eq!(names.len(), OwnProfile::COUNT);
    let mut seen = HashSet::new();
    for &name in names {
        assert!(name.starts_with("HikariSub."), "{name}");
        assert!(name.len() <= 64, "{name}");
        assert!(
            name.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')),
            "{name}"
        );
        assert!(seen.insert(name), "duplicate profile name {name}");
    }
}

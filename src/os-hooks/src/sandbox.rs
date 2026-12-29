use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Network access granted to a confined child process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Network {
    #[default]
    None,
    Any,
}

/// Paths and network policy a confined process may reach.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub read_execute: Vec<PathBuf>,
    pub read: Vec<PathBuf>,
    pub read_write: Vec<PathBuf>,
    pub network: Network,
    pub low_rights_helper: Option<PathBuf>,
}

/// Fixed sandbox profiles owned by HikariSub itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OwnProfile {
    Sidecar,
    Codex,
    Claude,
    Acp,
    OpenCode,
    Antigravity,
    LuaNodes,
}

impl OwnProfile {
    pub const COUNT: usize = 7;
    pub const ALL: [OwnProfile; Self::COUNT] = [
        Self::Sidecar,
        Self::Codex,
        Self::Claude,
        Self::Acp,
        Self::OpenCode,
        Self::Antigravity,
        Self::LuaNodes,
    ];
}

const OWN_PROFILE_NAMES: [&str; OwnProfile::COUNT] = [
    "HikariSub.AI.Sidecar",
    "HikariSub.AI.Codex",
    "HikariSub.AI.Claude",
    "HikariSub.AI.Acp",
    "HikariSub.AI.OpenCode",
    "HikariSub.AI.Antigravity",
    "HikariSub.Lua.Nodes",
];

/// Returns the fixed AppContainer / sandbox profile name for `profile`.
pub const fn profile_name(profile: OwnProfile) -> &'static str {
    match profile {
        OwnProfile::Sidecar => OWN_PROFILE_NAMES[0],
        OwnProfile::Codex => OWN_PROFILE_NAMES[1],
        OwnProfile::Claude => OWN_PROFILE_NAMES[2],
        OwnProfile::Acp => OWN_PROFILE_NAMES[3],
        OwnProfile::OpenCode => OWN_PROFILE_NAMES[4],
        OwnProfile::Antigravity => OWN_PROFILE_NAMES[5],
        OwnProfile::LuaNodes => OWN_PROFILE_NAMES[6],
    }
}

/// Returns all fixed profile names owned by HikariSub.
pub const fn own_profile_names() -> &'static [&'static str] {
    &OWN_PROFILE_NAMES
}

/// What the current machine enforces for a sandbox profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Coverage {
    pub files: bool,
    pub network: bool,
    pub missing: String,
}

impl Coverage {
    pub fn complete(&self) -> bool {
        self.files && self.network
    }
}

/// Captured exit status and streams from a sandboxed child process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxOutput {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Queries what this machine can enforce for `network` without starting a child process.
pub fn system_coverage(network: Network) -> Coverage {
    platform::system_coverage(network)
}

/// Runs the Windows low-rights confinement helper (`hikarisub-confine`), returning its exit code.
pub fn run_confine_helper() -> i32 {
    platform::run_confine_helper()
}

/// Handle to a child process started by [`Launcher`].
pub struct SandboxChild {
    inner: platform::ChildInner,
}

impl SandboxChild {
    pub fn id(&self) -> u32 {
        self.inner.id()
    }

    pub fn wait(&mut self) -> io::Result<i32> {
        self.inner.wait()
    }

    pub fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
        self.inner.wait_timeout(timeout)
    }

    pub fn wait_with_output(self, timeout: Duration) -> io::Result<SandboxOutput> {
        self.inner.wait_with_output(timeout)
    }
}

/// The whole environment and the folder a [`Launcher::start_piped`] child gets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChildSetup {
    pub environment: BTreeMap<String, String>,
    pub working_directory: Option<PathBuf>,
}

/// A child started by [`Launcher::start_piped`], with the parent's ends of its standard streams.
pub struct PipedChild {
    child: SandboxChild,
    launcher: Launcher,
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
}

impl PipedChild {
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    pub fn wait(&mut self) -> io::Result<i32> {
        self.child.wait()
    }

    pub fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
        self.child.wait_timeout(timeout)
    }

    pub fn runs(&self, pid: u32) -> bool {
        self.launcher.runs(pid)
    }

    /// Ends the child and every process it started, and reaps the child.
    pub fn kill_tree(&mut self) {
        self.child.inner.kill_group();
        self.launcher.kill_tree();
        let _ = self.child.wait();
    }
}

/// Starts child processes confined to an optional [`Profile`].
pub struct Launcher {
    inner: platform::LauncherInner,
}

impl Launcher {
    pub fn new(profile: Option<Profile>) -> Self {
        Self {
            inner: platform::LauncherInner::new(profile),
        }
    }

    pub fn coverage(&self) -> &Coverage {
        self.inner.coverage()
    }

    pub fn container_sid(&self) -> Option<&str> {
        self.inner.container_sid()
    }

    pub fn runs(&self, pid: u32) -> bool {
        self.inner.runs(pid)
    }

    pub fn spawn(&mut self, program: &Path, args: &[OsString]) -> io::Result<SandboxChild> {
        self.inner
            .spawn(program, args)
            .map(|inner| SandboxChild { inner })
    }

    /// Starts `program` in a session of its own with piped standard streams and exactly `setup`'s environment.
    pub fn start_piped(
        mut self,
        program: &Path,
        args: &[OsString],
        setup: &ChildSetup,
    ) -> io::Result<PipedChild> {
        let (inner, [stdin, stdout, stderr]) = self.inner.start_piped(program, args, setup)?;
        Ok(PipedChild {
            child: SandboxChild { inner },
            launcher: self,
            stdin: Some(stdin),
            stdout: Some(stdout),
            stderr: Some(stderr),
        })
    }

    pub fn kill_tree(&mut self) {
        self.inner.kill_tree();
    }
}

#[cfg(unix)]
pub use platform::ShortBusSocket;

#[cfg(windows)]
pub use platform::{grant_allow_ace_for_sid, has_allow_ace_for_sid, set_protected_dacl};

/// Safe probe entry point used by `hikari-os-hooks-test-helper sandbox-probe`.
pub mod probe {
    use std::fs::OpenOptions;
    use std::io::{self, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::process::Command;
    use std::thread;
    use std::time::Duration;

    fn report(action: &str, ok: bool, error: i64) {
        if ok {
            println!("{action}: ok");
        } else {
            println!("{action}: denied {error}");
        }
        let _ = io::stdout().flush();
    }

    fn open_file(action: &str, path: &str, write: bool) {
        let res = if write {
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(path)
        } else {
            OpenOptions::new().read(true).open(path)
        };
        match res {
            Ok(_) => report(action, true, 0),
            Err(e) => report(action, false, i64::from(e.raw_os_error().unwrap_or(-1))),
        }
    }

    fn tcp(action: &str, host: &str, port: &str) {
        let addr_str = format!("{host}:{port}");
        let Ok(addr) = addr_str.parse::<SocketAddr>() else {
            report(action, false, -1);
            return;
        };
        match TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
            Ok(_) => report(action, true, 0),
            Err(e) => report(action, false, i64::from(e.raw_os_error().unwrap_or(-1))),
        }
    }

    fn spawn_subprobe(rest: &[String]) -> i32 {
        let Ok(exe) = std::env::current_exe() else {
            report("spawn", false, -1);
            return 0;
        };
        match Command::new(exe).arg("sandbox-probe").args(rest).status() {
            Ok(_) => 0,
            Err(e) => {
                report("spawn", false, i64::from(e.raw_os_error().unwrap_or(-1)));
                0
            }
        }
    }

    /// Executes the sequence of probe actions and prints `<action>: ok|denied <code>` lines.
    pub fn run(args: &[String]) -> i32 {
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "spawn" => return spawn_subprobe(&args[i + 1..]),
                "read" if i + 1 < args.len() => {
                    open_file(&format!("read {}", args[i + 1]), &args[i + 1], false);
                    i += 2;
                }
                "write" if i + 1 < args.len() => {
                    open_file(&format!("write {}", args[i + 1]), &args[i + 1], true);
                    i += 2;
                }
                "env" if i + 1 < args.len() => {
                    println!("env {}={:?}", args[i + 1], std::env::var(&args[i + 1]).ok());
                    i += 2;
                }
                "cwd" => {
                    let cwd = std::env::current_dir().unwrap_or_default();
                    println!("cwd {}", cwd.display());
                    i += 1;
                }
                "stdin" => {
                    let mut line = String::new();
                    let _ = io::stdin().read_line(&mut line);
                    println!("stdin {}", line.trim_end());
                    i += 1;
                }
                "sleep" if i + 1 < args.len() => {
                    let secs = args[i + 1].parse::<u64>().unwrap_or(0);
                    thread::sleep(Duration::from_secs(secs));
                    i += 2;
                }
                "tcp" if i + 2 < args.len() => {
                    tcp("tcp", &args[i + 1], &args[i + 2]);
                    i += 3;
                }
                #[cfg(unix)]
                "unix" if i + 1 < args.len() => {
                    let (ok, err) = super::platform::probe_unix(&args[i + 1]);
                    report("unix", ok, err);
                    i += 2;
                }
                #[cfg(target_os = "linux")]
                "uring" => {
                    let (ok, err) = super::platform::probe_uring();
                    report("uring", ok, err);
                    i += 1;
                }
                #[cfg(target_os = "linux")]
                "userns" => {
                    let (ok, err) = super::platform::probe_userns();
                    report("userns", ok, err);
                    i += 1;
                }
                #[cfg(windows)]
                "low" => {
                    let (ok, err) = super::platform::probe_low_integrity();
                    report("low", ok, err);
                    i += 1;
                }
                #[cfg(windows)]
                "desktop" => {
                    let (ok, err) = super::platform::probe_own_desktop();
                    report("desktop", ok, err);
                    i += 1;
                }
                #[cfg(windows)]
                "list" if i + 1 < args.len() => {
                    match std::fs::read_dir(&args[i + 1]) {
                        Ok(_) => report(&format!("list {}", args[i + 1]), true, 0),
                        Err(e) => report(
                            &format!("list {}", args[i + 1]),
                            false,
                            i64::from(e.raw_os_error().unwrap_or(-1)),
                        ),
                    }
                    i += 2;
                }
                other => {
                    println!("{other}: unknown");
                    return 2;
                }
            }
        }
        0
    }
}

#[cfg(unix)]
mod platform {
    use super::{ChildSetup, Coverage, Network, Profile, SandboxOutput};
    use std::ffi::{CString, OsString};
    use std::fs::{self, File};
    use std::io::{self, Read};
    use std::os::fd::OwnedFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::DirBuilderExt;
    use std::os::unix::net::UnixStream;
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    /// Manages a Unix domain socket path, falling back to a `0o700` temp dir when `preferred` exceeds `sun_path`.
    pub struct ShortBusSocket {
        path: PathBuf,
        fallback_dir: Option<PathBuf>,
    }

    impl ShortBusSocket {
        pub fn new(preferred: &Path) -> io::Result<Self> {
            if Self::fits_unix_path(preferred) {
                return Ok(Self {
                    path: preferred.to_path_buf(),
                    fallback_dir: None,
                });
            }
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let pid = std::process::id();
            for _ in 0..64 {
                let n = COUNTER.fetch_add(1, Ordering::Relaxed);
                let dir = PathBuf::from(format!("/tmp/hk-sb-{pid}-{n}"));
                let mut builder = fs::DirBuilder::new();
                builder.mode(0o700);
                match builder.create(&dir) {
                    Ok(()) => {
                        let path = dir.join("b");
                        return Ok(Self {
                            path,
                            fallback_dir: Some(dir),
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            }
            Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "failed to allocate short socket fallback directory",
            ))
        }

        pub fn fits_unix_path(candidate: &Path) -> bool {
            // SAFETY: Zeroed sockaddr_un is only inspected for the compile-time length of sun_path.
            let dummy: libc::sockaddr_un = unsafe { std::mem::zeroed() };
            let max_len = dummy.sun_path.len().saturating_sub(1);
            candidate.as_os_str().as_bytes().len() <= max_len
        }

        pub fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for ShortBusSocket {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
            if let Some(dir) = &self.fallback_dir {
                let _ = fs::remove_dir_all(dir);
            }
        }
    }

    pub fn probe_unix(path: &str) -> (bool, i64) {
        match UnixStream::connect(path) {
            Ok(_) => (true, 0),
            Err(e) => (false, i64::from(e.raw_os_error().unwrap_or(-1))),
        }
    }

    pub fn run_confine_helper() -> i32 {
        0x4846
    }

    pub struct ChildInner {
        child: Child,
    }

    impl ChildInner {
        pub fn id(&self) -> u32 {
            self.child.id()
        }

        pub fn kill_group(&self) {
            if let Ok(pid) = libc::pid_t::try_from(self.child.id())
                && pid > 1
            {
                // SAFETY: `start_piped` made the child lead its own session, so the group holds only its processes.
                unsafe { libc::killpg(pid, libc::SIGKILL) };
            }
        }

        pub fn wait(&mut self) -> io::Result<i32> {
            let status = self.child.wait()?;
            Ok(status.code().unwrap_or(-1))
        }

        pub fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(status) = self.child.try_wait()? {
                    return Ok(Some(status.code().unwrap_or(-1)));
                }
                if Instant::now() >= deadline {
                    return Ok(None);
                }
                thread::sleep(Duration::from_millis(10));
            }
        }

        pub fn wait_with_output(mut self, timeout: Duration) -> io::Result<SandboxOutput> {
            let mut stdout_pipe = self.child.stdout.take();
            let mut stderr_pipe = self.child.stderr.take();
            let out_t = thread::spawn(move || {
                let mut buf = Vec::new();
                if let Some(ref mut p) = stdout_pipe {
                    let _ = p.read_to_end(&mut buf);
                }
                buf
            });
            let err_t = thread::spawn(move || {
                let mut buf = Vec::new();
                if let Some(ref mut p) = stderr_pipe {
                    let _ = p.read_to_end(&mut buf);
                }
                buf
            });
            let exit_code = match self.wait_timeout(timeout)? {
                Some(code) => code,
                None => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    let _ = out_t.join();
                    let _ = err_t.join();
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "sandboxed child timed out",
                    ));
                }
            };
            let stdout = out_t.join().unwrap_or_default();
            let stderr = err_t.join().unwrap_or_default();
            Ok(SandboxOutput {
                exit_code,
                stdout,
                stderr,
            })
        }
    }

    #[cfg(target_os = "linux")]
    mod ll {
        pub const CREATE_RULESET_VERSION: u32 = 1 << 0;
        pub const RULE_PATH_BENEATH: u32 = 1;

        pub const EXECUTE: u64 = 1 << 0;
        pub const WRITE_FILE: u64 = 1 << 1;
        pub const READ_FILE: u64 = 1 << 2;
        pub const READ_DIR: u64 = 1 << 3;
        pub const REMOVE_DIR: u64 = 1 << 4;
        pub const REMOVE_FILE: u64 = 1 << 5;
        pub const MAKE_CHAR: u64 = 1 << 6;
        pub const MAKE_DIR: u64 = 1 << 7;
        pub const MAKE_REG: u64 = 1 << 8;
        pub const MAKE_SOCK: u64 = 1 << 9;
        pub const MAKE_FIFO: u64 = 1 << 10;
        pub const MAKE_BLOCK: u64 = 1 << 11;
        pub const MAKE_SYM: u64 = 1 << 12;
        pub const REFER: u64 = 1 << 13;
        pub const TRUNCATE: u64 = 1 << 14;
        pub const IOCTL_DEV: u64 = 1 << 15;
        pub const RESOLVE_UNIX: u64 = 1 << 16;

        pub const BIND_TCP: u64 = 1 << 0;
        pub const CONNECT_TCP: u64 = 1 << 1;
        pub const BIND_UDP: u64 = 1 << 2;
        pub const CONNECT_SEND_UDP: u64 = 1 << 3;

        pub const SCOPE_ABSTRACT_UNIX: u64 = 1 << 0;
        pub const SCOPE_SIGNAL: u64 = 1 << 1;

        pub const FILE_RIGHTS: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE | IOCTL_DEV;

        pub const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
        pub const SYS_LANDLOCK_ADD_RULE: libc::c_long = 445;
        pub const SYS_LANDLOCK_RESTRICT_SELF: libc::c_long = 446;

        #[repr(C)]
        pub struct RulesetAttr {
            pub handled_access_fs: u64,
            pub handled_access_net: u64,
            pub scoped: u64,
        }

        #[repr(C, packed)]
        pub struct PathBeneathAttr {
            pub allowed_access: u64,
            pub parent_fd: i32,
        }

        const _: () = assert!(std::mem::size_of::<PathBeneathAttr>() == 12);

        pub fn abi() -> i32 {
            // SAFETY: Querying Landlock ABI version with NULL attr and size 0 is defined by the kernel UAPI.
            let version = unsafe {
                libc::syscall(
                    SYS_LANDLOCK_CREATE_RULESET,
                    std::ptr::null::<RulesetAttr>(),
                    0usize,
                    CREATE_RULESET_VERSION,
                )
            };
            if version < 0 { 0 } else { version as i32 }
        }

        pub fn handled_fs(abi: i32) -> u64 {
            let mut rights = EXECUTE
                | WRITE_FILE
                | READ_FILE
                | READ_DIR
                | REMOVE_DIR
                | REMOVE_FILE
                | MAKE_CHAR
                | MAKE_DIR
                | MAKE_REG
                | MAKE_SOCK
                | MAKE_FIFO
                | MAKE_BLOCK
                | MAKE_SYM;
            if abi >= 2 {
                rights |= REFER;
            }
            if abi >= 3 {
                rights |= TRUNCATE;
            }
            if abi >= 5 {
                rights |= IOCTL_DEV;
            }
            if abi >= 9 {
                rights |= RESOLVE_UNIX;
            }
            rights
        }

        pub fn handled_net(abi: i32) -> u64 {
            let mut rights = 0;
            if abi >= 4 {
                rights |= BIND_TCP | CONNECT_TCP;
            }
            if abi >= 10 {
                rights |= BIND_UDP | CONNECT_SEND_UDP;
            }
            rights
        }
    }

    #[cfg(target_os = "linux")]
    pub fn probe_uring() -> (bool, i64) {
        let mut params = [0u8; 120];
        // SAFETY: Passing a zeroed 120-byte io_uring_params buffer to SYS_io_uring_setup.
        let fd = unsafe { libc::syscall(libc::SYS_io_uring_setup, 1u32, params.as_mut_ptr()) };
        if fd >= 0 {
            // SAFETY: Closing the file descriptor returned by io_uring_setup.
            unsafe { libc::close(fd as libc::c_int) };
            (true, 0)
        } else {
            let err = io::Error::last_os_error().raw_os_error().unwrap_or(-1);
            (false, i64::from(err))
        }
    }

    #[cfg(target_os = "linux")]
    pub fn probe_userns() -> (bool, i64) {
        // SAFETY: unshare(CLONE_NEWUSER) takes no pointers and reports status via errno.
        let rc = unsafe { libc::unshare(libc::CLONE_NEWUSER) };
        if rc == 0 {
            (true, 0)
        } else {
            let err = io::Error::last_os_error().raw_os_error().unwrap_or(-1);
            (false, i64::from(err))
        }
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    mod seccomp {
        use super::Network;

        pub const SECCOMP_SET_MODE_FILTER: libc::c_ulong = 1;
        #[cfg(target_arch = "x86_64")]
        const NATIVE_AUDIT_ARCH: u32 = 0xC000_003E;
        #[cfg(target_arch = "aarch64")]
        const NATIVE_AUDIT_ARCH: u32 = 0xC000_00B7;
        const BPF_LD: u16 = 0x00;
        const BPF_W: u16 = 0x00;
        const BPF_ABS: u16 = 0x20;
        const BPF_JMP: u16 = 0x05;
        const BPF_JEQ: u16 = 0x10;
        const BPF_JGE: u16 = 0x30;
        const BPF_JSET: u16 = 0x40;
        const BPF_K: u16 = 0x00;
        const BPF_RET: u16 = 0x06;

        const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
        const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
        const SECCOMP_RET_ALLOW: u32 = 0x7FFF_0000;

        #[repr(C)]
        struct SeccompData {
            nr: i32,
            arch: u32,
            instruction_pointer: u64,
            args: [u64; 6],
        }

        const OFFSET_NR: u32 = std::mem::offset_of!(SeccompData, nr) as u32;
        const OFFSET_ARCH: u32 = std::mem::offset_of!(SeccompData, arch) as u32;
        const OFFSET_ARG0: u32 = std::mem::offset_of!(SeccompData, args) as u32;

        const _: () = assert!(OFFSET_NR == 0 && OFFSET_ARCH == 4 && OFFSET_ARG0 == 16);

        #[repr(C)]
        #[derive(Clone, Copy)]
        pub struct SockFilter {
            pub code: u16,
            pub jt: u8,
            pub jf: u8,
            pub k: u32,
        }

        #[repr(C)]
        pub struct SockFprog {
            pub len: u16,
            pub filter: *const SockFilter,
        }

        struct FilterBuilder {
            code: Vec<SockFilter>,
        }

        impl FilterBuilder {
            fn new() -> Self {
                Self { code: Vec::new() }
            }

            fn stmt(&mut self, code: u16, k: u32) {
                self.code.push(SockFilter {
                    code,
                    jt: 0,
                    jf: 0,
                    k,
                });
            }

            fn jump(&mut self, code: u16, k: u32, jt: u8, jf: u8) {
                self.code.push(SockFilter { code, jt, jf, k });
            }

            fn load(&mut self, offset: u32) {
                self.stmt(BPF_LD | BPF_W | BPF_ABS, offset);
            }

            fn ret(&mut self, value: u32) {
                self.stmt(BPF_RET | BPF_K, value);
            }

            fn arch(&mut self) {
                self.load(OFFSET_ARCH);
                self.jump(BPF_JMP | BPF_JEQ | BPF_K, NATIVE_AUDIT_ARCH, 1, 0);
                self.ret(SECCOMP_RET_KILL_PROCESS);
                self.load(OFFSET_NR);
                self.jump(BPF_JMP | BPF_JGE | BPF_K, 0x4000_0000, 0, 1);
                self.ret(SECCOMP_RET_ERRNO | (libc::ENOSYS as u32));
            }

            fn deny(&mut self, nr: libc::c_long, error: libc::c_int) {
                self.jump(BPF_JMP | BPF_JEQ | BPF_K, nr as u32, 0, 1);
                self.ret(SECCOMP_RET_ERRNO | (error as u32));
            }

            fn deny_flags(&mut self, nr: libc::c_long, mask: u32, error: libc::c_int) {
                self.jump(BPF_JMP | BPF_JEQ | BPF_K, nr as u32, 0, 4);
                self.load(OFFSET_ARG0);
                self.jump(BPF_JMP | BPF_JSET | BPF_K, mask, 0, 1);
                self.ret(SECCOMP_RET_ERRNO | (error as u32));
                self.ret(SECCOMP_RET_ALLOW);
            }

            fn socket_families(&mut self, families: &[u32]) {
                let n = families.len() as u8;
                self.jump(BPF_JMP | BPF_JEQ | BPF_K, libc::SYS_socket as u32, 0, n + 3);
                self.load(OFFSET_ARG0);
                let mut left = n;
                for &family in families {
                    self.jump(BPF_JMP | BPF_JEQ | BPF_K, family, left, 0);
                    left -= 1;
                }
                self.ret(SECCOMP_RET_ERRNO | (libc::EACCES as u32));
                self.ret(SECCOMP_RET_ALLOW);
            }

            fn allow(&mut self) {
                self.ret(SECCOMP_RET_ALLOW);
            }
        }

        pub fn available() -> bool {
            // SAFETY: PR_GET_SECCOMP probes whether seccomp is supported without modifying state.
            unsafe { libc::prctl(libc::PR_GET_SECCOMP, 0, 0, 0, 0) >= 0 }
        }

        pub fn filter_for(network: Network) -> Vec<SockFilter> {
            let mut f = FilterBuilder::new();
            f.arch();
            for nr in [
                libc::SYS_io_uring_setup,
                libc::SYS_io_uring_enter,
                libc::SYS_io_uring_register,
                libc::SYS_clone3,
            ] {
                f.deny(nr, libc::ENOSYS);
            }
            for nr in [
                libc::SYS_ptrace,
                libc::SYS_process_vm_readv,
                libc::SYS_process_vm_writev,
                libc::SYS_unshare,
                libc::SYS_setns,
                libc::SYS_mount,
                libc::SYS_umount2,
                libc::SYS_pivot_root,
                libc::SYS_move_mount,
                libc::SYS_open_tree,
                libc::SYS_fsopen,
                libc::SYS_fsmount,
                libc::SYS_bpf,
                libc::SYS_perf_event_open,
                libc::SYS_userfaultfd,
                libc::SYS_keyctl,
                libc::SYS_add_key,
                libc::SYS_request_key,
            ] {
                f.deny(nr, libc::EPERM);
            }
            match network {
                Network::None => f.deny(libc::SYS_socket, libc::EACCES),
                Network::Any => f.socket_families(&[
                    libc::AF_INET as u32,
                    libc::AF_INET6 as u32,
                    libc::AF_NETLINK as u32,
                ]),
            }
            let ns_flags = (libc::CLONE_NEWUSER
                | libc::CLONE_NEWNS
                | libc::CLONE_NEWNET
                | libc::CLONE_NEWPID
                | libc::CLONE_NEWIPC
                | libc::CLONE_NEWUTS
                | libc::CLONE_NEWCGROUP) as u32;
            f.deny_flags(libc::SYS_clone, ns_flags, libc::EPERM);
            f.allow();
            f.code
        }
    }

    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    mod seccomp {
        use super::Network;

        #[repr(C)]
        #[derive(Clone, Copy)]
        pub struct SockFilter {
            pub code: u16,
            pub jt: u8,
            pub jf: u8,
            pub k: u32,
        }

        pub fn available() -> bool {
            false
        }

        pub fn filter_for(_network: Network) -> Vec<SockFilter> {
            Vec::new()
        }
    }

    #[cfg(target_os = "linux")]
    const K_LIBRARIES: &[&str] = &["/usr/lib", "/usr/lib64", "/lib", "/lib64"];

    #[cfg(target_os = "linux")]
    const K_SYSTEM_READS: &[&str] = &[
        "/etc/ld.so.cache",
        "/etc/ssl",
        "/etc/pki",
        "/etc/ca-certificates",
        "/usr/share/ca-certificates",
        "/etc/localtime",
        "/usr/share/zoneinfo",
        "/dev/urandom",
        "/dev/random",
        "/proc/self",
        "/proc/cpuinfo",
        "/proc/meminfo",
        "/proc/stat",
        "/sys/devices/system/cpu",
        "/sys/fs/cgroup",
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/nsswitch.conf",
        "/etc/host.conf",
        "/etc/gai.conf",
    ];

    #[cfg(target_os = "linux")]
    const K_SYSTEM_READ_WRITES: &[&str] = &["/dev/null", "/dev/zero"];

    #[cfg(target_os = "linux")]
    const ACCESS_READ: u64 = ll::READ_FILE | ll::READ_DIR;
    #[cfg(target_os = "linux")]
    const ACCESS_READ_EXECUTE: u64 = ACCESS_READ | ll::EXECUTE;
    #[cfg(target_os = "linux")]
    const ACCESS_READ_WRITE: u64 = ACCESS_READ
        | ll::WRITE_FILE
        | ll::REMOVE_DIR
        | ll::REMOVE_FILE
        | ll::MAKE_DIR
        | ll::MAKE_REG
        | ll::MAKE_SYM
        | ll::MAKE_FIFO
        | ll::MAKE_SOCK
        | ll::REFER
        | ll::TRUNCATE;

    fn coverage_of(abi: i32, seccomp_ok: bool) -> Coverage {
        let files = abi >= 1;
        let mut missing = Vec::new();
        if !files {
            missing.push("Landlock isn't available in this kernel, so files aren't confined");
        }
        if !seccomp_ok {
            missing.push("seccomp isn't available, so the network isn't confined");
        }
        Coverage {
            files,
            network: seccomp_ok,
            missing: missing.join("; "),
        }
    }

    pub fn system_coverage(_network: Network) -> Coverage {
        #[cfg(target_os = "linux")]
        let abi = ll::abi();
        #[cfg(not(target_os = "linux"))]
        let abi = 0;
        coverage_of(abi, seccomp::available())
    }

    struct PathRule {
        path: CString,
        access: u64,
    }

    struct PreExecPlan {
        enabled: bool,
        #[cfg(target_os = "linux")]
        abi: i32,
        #[cfg(target_os = "linux")]
        network: Network,
        #[cfg(target_os = "linux")]
        rules: Vec<PathRule>,
        #[cfg(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        filter: Vec<seccomp::SockFilter>,
    }

    pub struct LauncherInner {
        coverage: Coverage,
        plan: Arc<PreExecPlan>,
    }

    impl LauncherInner {
        pub fn new(profile: Option<Profile>) -> Self {
            let Some(profile) = profile else {
                return Self {
                    coverage: Coverage {
                        files: false,
                        network: false,
                        missing: "started without a sandbox".to_owned(),
                    },
                    plan: Arc::new(PreExecPlan {
                        enabled: false,
                        #[cfg(target_os = "linux")]
                        abi: 0,
                        #[cfg(target_os = "linux")]
                        network: Network::None,
                        #[cfg(target_os = "linux")]
                        rules: Vec::new(),
                        #[cfg(all(
                            target_os = "linux",
                            any(target_arch = "x86_64", target_arch = "aarch64")
                        ))]
                        filter: Vec::new(),
                    }),
                };
            };

            #[cfg(target_os = "linux")]
            let abi = ll::abi();
            #[cfg(not(target_os = "linux"))]
            let abi = 0;
            let seccomp_ok = seccomp::available();
            let coverage = coverage_of(abi, seccomp_ok);

            #[cfg(target_os = "linux")]
            let mut rules = Vec::new();
            #[cfg(target_os = "linux")]
            if abi >= 1 {
                let mut add_paths = |paths: &[PathBuf], access: u64| {
                    let handled = ll::handled_fs(abi);
                    for path in paths {
                        let Ok(meta) = fs::metadata(path) else {
                            continue;
                        };
                        let abs = std::path::absolute(path).unwrap_or_else(|_| path.clone());
                        let Ok(cpath) = CString::new(abs.as_os_str().as_bytes()) else {
                            continue;
                        };
                        let allowed = if meta.is_dir() {
                            access
                        } else {
                            access & ll::FILE_RIGHTS
                        } & handled;
                        rules.push(PathRule {
                            path: cpath,
                            access: allowed,
                        });
                    }
                };
                let lib_paths: Vec<PathBuf> = K_LIBRARIES.iter().map(PathBuf::from).collect();
                let read_paths: Vec<PathBuf> = K_SYSTEM_READS.iter().map(PathBuf::from).collect();
                let rw_paths: Vec<PathBuf> =
                    K_SYSTEM_READ_WRITES.iter().map(PathBuf::from).collect();
                add_paths(&lib_paths, ACCESS_READ_EXECUTE);
                add_paths(&read_paths, ACCESS_READ);
                add_paths(&rw_paths, ACCESS_READ | ll::WRITE_FILE);
                add_paths(&profile.read_execute, ACCESS_READ_EXECUTE);
                add_paths(&profile.read, ACCESS_READ);
                add_paths(&profile.read_write, ACCESS_READ_WRITE);
            }

            #[cfg(all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            ))]
            let filter = if seccomp_ok {
                seccomp::filter_for(profile.network)
            } else {
                Vec::new()
            };

            Self {
                coverage,
                plan: Arc::new(PreExecPlan {
                    enabled: true,
                    #[cfg(target_os = "linux")]
                    abi,
                    #[cfg(target_os = "linux")]
                    network: profile.network,
                    #[cfg(target_os = "linux")]
                    rules,
                    #[cfg(all(
                        target_os = "linux",
                        any(target_arch = "x86_64", target_arch = "aarch64")
                    ))]
                    filter,
                }),
            }
        }

        pub fn coverage(&self) -> &Coverage {
            &self.coverage
        }

        pub fn container_sid(&self) -> Option<&str> {
            None
        }

        pub fn runs(&self, _pid: u32) -> bool {
            false
        }

        pub fn spawn(&mut self, program: &Path, args: &[OsString]) -> io::Result<ChildInner> {
            let mut cmd = Command::new(program);
            cmd.args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            self.confine(&mut cmd);
            let child = cmd.spawn()?;
            Ok(ChildInner { child })
        }

        pub fn start_piped(
            &mut self,
            program: &Path,
            args: &[OsString],
            setup: &ChildSetup,
        ) -> io::Result<(ChildInner, [File; 3])> {
            let mut cmd = Command::new(program);
            cmd.args(args)
                .env_clear()
                .envs(&setup.environment)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if let Some(dir) = &setup.working_directory {
                cmd.current_dir(dir);
            }
            // SAFETY: setsid is async-signal-safe and takes no pointers.
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            self.confine(&mut cmd);
            let mut child = cmd.spawn()?;
            let missing = || io::Error::other("a standard stream wasn't piped");
            let stdin = OwnedFd::from(child.stdin.take().ok_or_else(missing)?);
            let stdout = OwnedFd::from(child.stdout.take().ok_or_else(missing)?);
            let stderr = OwnedFd::from(child.stderr.take().ok_or_else(missing)?);
            Ok((
                ChildInner { child },
                [stdin.into(), stdout.into(), stderr.into()],
            ))
        }

        #[cfg(target_os = "linux")]
        fn confine(&self, cmd: &mut Command) {
            let plan = Arc::clone(&self.plan);
            if plan.enabled {
                // SAFETY: Closure performs only async-signal-safe syscalls on pre-allocated buffers.
                unsafe {
                    cmd.pre_exec(move || enter_linux_sandbox(&plan));
                }
            }
        }

        #[cfg(not(target_os = "linux"))]
        fn confine(&self, _cmd: &mut Command) {}

        pub fn kill_tree(&mut self) {}
    }

    #[cfg(target_os = "linux")]
    fn enter_linux_sandbox(plan: &PreExecPlan) -> io::Result<()> {
        // SAFETY: PR_SET_NO_NEW_PRIVS is async-signal-safe and required before Landlock/seccomp.
        if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        if plan.abi >= 1 {
            let attr = ll::RulesetAttr {
                handled_access_fs: ll::handled_fs(plan.abi),
                handled_access_net: if plan.network == Network::None {
                    ll::handled_net(plan.abi)
                } else {
                    0
                },
                scoped: if plan.abi >= 6 {
                    ll::SCOPE_ABSTRACT_UNIX | ll::SCOPE_SIGNAL
                } else {
                    0
                },
            };
            // SAFETY: Passing a stack-allocated RulesetAttr with its exact byte size to landlock_create_ruleset.
            let ruleset = unsafe {
                libc::syscall(
                    ll::SYS_LANDLOCK_CREATE_RULESET,
                    &attr as *const ll::RulesetAttr,
                    std::mem::size_of::<ll::RulesetAttr>(),
                    0u32,
                )
            };
            if ruleset < 0 {
                return Err(io::Error::last_os_error());
            }
            let ruleset_fd = ruleset as libc::c_int;
            for rule in &plan.rules {
                // SAFETY: `rule.path` is a pre-allocated NUL-terminated CString; open(O_PATH) is async-signal-safe.
                let fd = unsafe { libc::open(rule.path.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
                if fd < 0 {
                    continue;
                }
                let beneath = ll::PathBeneathAttr {
                    allowed_access: rule.access,
                    parent_fd: fd,
                };
                // SAFETY: `beneath` is packed 12 bytes matching landlock_path_beneath_attr and `fd` is open.
                let added = unsafe {
                    libc::syscall(
                        ll::SYS_LANDLOCK_ADD_RULE,
                        ruleset_fd,
                        ll::RULE_PATH_BENEATH,
                        &beneath as *const ll::PathBeneathAttr,
                        0u32,
                    )
                };
                let err = io::Error::last_os_error();
                // SAFETY: Closing the O_PATH file descriptor opened above.
                unsafe { libc::close(fd) };
                if added != 0 {
                    // SAFETY: Closing ruleset fd on error path.
                    unsafe { libc::close(ruleset_fd) };
                    return Err(err);
                }
            }
            // SAFETY: Applying the populated Landlock ruleset to the current thread.
            let restricted =
                unsafe { libc::syscall(ll::SYS_LANDLOCK_RESTRICT_SELF, ruleset_fd, 0u32) };
            let err = io::Error::last_os_error();
            // SAFETY: Closing ruleset fd after landlock_restrict_self.
            unsafe { libc::close(ruleset_fd) };
            if restricted != 0 {
                return Err(err);
            }
        }
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        if !plan.filter.is_empty() {
            let prog = seccomp::SockFprog {
                len: plan.filter.len() as u16,
                filter: plan.filter.as_ptr(),
            };
            // SAFETY: `plan.filter` is pre-allocated and immutable for the lifetime of the syscall.
            if unsafe {
                libc::syscall(
                    libc::SYS_seccomp,
                    seccomp::SECCOMP_SET_MODE_FILTER,
                    0u32,
                    &prog as *const seccomp::SockFprog,
                )
            } != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::coverage_of;

        #[test]
        fn a_kernel_without_seccomp_never_counts_as_fully_confined() {
            for landlock_abi in [0, 8, 10] {
                let coverage = coverage_of(landlock_abi, false);
                assert!(!coverage.complete(), "{coverage:?}");
                assert!(coverage.missing.contains("seccomp"), "{coverage:?}");
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::{ChildSetup, Coverage, Network, Profile, SandboxOutput};
    use crate::user_alone::{IntegrityLabel, current_user_sid_string, set_integrity_label};
    use std::collections::BTreeMap;
    use std::ffi::{OsStr, OsString, c_void};
    use std::fs::{self, File};
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_BAD_ARGUMENTS,
        ERROR_ILLEGAL_DLL_RELOCATION, ERROR_SUCCESS, GENERIC_ALL, GENERIC_EXECUTE, GENERIC_READ,
        GENERIC_WRITE, GetLastError, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, LocalFree,
        SetHandleInformation, SetLastError, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        ConvertStringSidToSidW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID,
        TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
    };
    use windows_sys::Win32::Security::Isolation::{
        CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
    };
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_REVISION, AddAccessAllowedAce,
        CreateRestrictedToken, CreateWellKnownSid, DACL_SECURITY_INFORMATION,
        DISABLE_MAX_PRIVILEGE, EqualSid, FreeSid, GENERIC_MAPPING, GetAce, GetLengthSid,
        GetSecurityDescriptorDacl, GetSidSubAuthority, GetSidSubAuthorityCount,
        GetTokenInformation, INHERIT_ONLY_ACE, InitializeAcl, MapGenericMask, NO_INHERITANCE,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
        SECURITY_CAPABILITIES, SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES,
        SUB_CONTAINERS_AND_OBJECTS_INHERIT, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
        TOKEN_ASSIGN_PRIMARY, TOKEN_DEFAULT_DACL, TOKEN_DUPLICATE, TOKEN_MANDATORY_LABEL,
        TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER, TokenDefaultDacl, TokenIntegrityLevel, TokenOwner,
        TokenUser, WELL_KNOWN_SID_TYPE, WinBuiltinAccountOperatorsSid, WinBuiltinAdministratorsSid,
        WinBuiltinAnyPackageSid, WinBuiltinBackupOperatorsSid,
        WinBuiltinNetworkConfigurationOperatorsSid, WinBuiltinPowerUsersSid,
        WinBuiltinPrintOperatorsSid, WinBuiltinSystemOperatorsSid, WinCapabilityInternetClientSid,
        WinLocalSystemSid, WinLowLabelSid,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, ReadFile,
    };
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleCtrlHandler,
    };
    use windows_sys::Win32::System::Environment::GetCommandLineW;
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_UILIMIT_DESKTOP,
        JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
        JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES,
        JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
        JOB_OBJECT_UILIMIT_WRITECLIPBOARD, JOBOBJECT_BASIC_UI_RESTRICTIONS,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicUIRestrictions,
        JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Pipes::CreatePipe;
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, CreateDesktopW, GetProcessWindowStation, GetThreadDesktop,
        GetUserObjectInformationW, HDESK, UOI_NAME,
    };
    use windows_sys::Win32::System::SystemServices::{
        ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE, SE_GROUP_ENABLED, SE_GROUP_INTEGRITY,
        SECURITY_MANDATORY_LOW_RID,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateMutexW, CreateProcessAsUserW,
        CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
        GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetExitCodeProcess, INFINITE,
        InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess,
        OpenProcessToken, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
        PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, ReleaseMutex, STARTF_USESTDHANDLES, STARTUPINFOEXW,
        STARTUPINFOW, UpdateProcThreadAttribute, WaitForSingleObject,
    };

    const CONFINE_REFUSED: i32 = 0x4846;
    const HRESULT_ERROR_ALREADY_EXISTS: i32 =
        ((ERROR_ALREADY_EXISTS & 0xFFFF) | 0x8007_0000) as i32;

    struct OwnedHandle(HANDLE);

    // SAFETY: Win32 kernel object handles can be transferred across threads.
    unsafe impl Send for OwnedHandle {}

    impl OwnedHandle {
        fn new(raw: HANDLE) -> Option<Self> {
            if raw.is_null() || raw == INVALID_HANDLE_VALUE {
                None
            } else {
                Some(Self(raw))
            }
        }

        fn raw(&self) -> HANDLE {
            self.0
        }

        fn into_file(self) -> File {
            let raw = self.0;
            std::mem::forget(self);
            // SAFETY: `raw` is a valid handle this value owned; the File now closes it.
            unsafe { File::from_raw_handle(raw) }
        }
    }

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                // SAFETY: `self.0` is an owned valid Win32 handle.
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    struct OwnedDesktop(HDESK);

    // SAFETY: Win32 desktop handle is closed exclusively on drop.
    unsafe impl Send for OwnedDesktop {}

    impl Drop for OwnedDesktop {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was returned by CreateDesktopW.
                unsafe { CloseDesktop(self.0) };
            }
        }
    }

    struct OwnedAppContainerSid(PSID);

    // SAFETY: AppContainer SID is freed exclusively via FreeSid on drop.
    unsafe impl Send for OwnedAppContainerSid {}

    impl OwnedAppContainerSid {
        fn raw(&self) -> PSID {
            self.0
        }
    }

    impl Drop for OwnedAppContainerSid {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by CreateAppContainerProfile / DeriveAppContainerSidFromAppContainerName.
                unsafe { FreeSid(self.0) };
            }
        }
    }

    struct LocalFreeGuard(*mut c_void);

    impl Drop for LocalFreeGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by a Win32 API documented to use LocalFree.
                unsafe { LocalFree(self.0) };
            }
        }
    }

    const NOT_RELOCATABLE: &str =
        "Windows can’t start this program in a sandbox, because its file has no relocation table";

    struct ProcThreadAttrList {
        buf: Vec<u8>,
        initialized: bool,
    }

    impl ProcThreadAttrList {
        fn new(count: u32) -> io::Result<Self> {
            let mut size = 0usize;
            // SAFETY: First call queries required attribute list buffer size.
            unsafe {
                InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &mut size);
            }
            if size == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut buf = vec![0u8; size];
            let list: LPPROC_THREAD_ATTRIBUTE_LIST = buf.as_mut_ptr().cast();
            // SAFETY: `buf` has `size` bytes as requested by InitializeProcThreadAttributeList.
            let ok = unsafe { InitializeProcThreadAttributeList(list, count, 0, &mut size) };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                buf,
                initialized: true,
            })
        }

        fn as_mut_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
            self.buf.as_mut_ptr().cast()
        }
    }

    impl Drop for ProcThreadAttrList {
        fn drop(&mut self) {
            if self.initialized {
                // SAFETY: Deleting attribute list before freeing its backing buffer `self.buf`.
                unsafe { DeleteProcThreadAttributeList(self.as_mut_ptr()) };
            }
        }
    }

    fn wide_str(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn wide_os(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn native_path_string(path: &Path) -> String {
        let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        abs.to_string_lossy().replace('/', "\\")
    }

    fn quote_win_arg(arg: &OsStr) -> Vec<u16> {
        let raw: Vec<u16> = arg.encode_wide().collect();
        let needs_quotes = raw.is_empty()
            || raw
                .iter()
                .any(|&c| c == b' ' as u16 || c == b'\t' as u16 || c == b'"' as u16);
        if !needs_quotes {
            return raw;
        }
        let mut out = Vec::with_capacity(raw.len() + 2);
        out.push(b'"' as u16);
        let mut backslashes = 0usize;
        for c in raw {
            if c == b'\\' as u16 {
                backslashes += 1;
            } else if c == b'"' as u16 {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push(b'\\' as u16);
                }
                out.push(b'"' as u16);
                backslashes = 0;
            } else {
                for _ in 0..backslashes {
                    out.push(b'\\' as u16);
                }
                backslashes = 0;
                out.push(c);
            }
        }
        for _ in 0..(backslashes * 2) {
            out.push(b'\\' as u16);
        }
        out.push(b'"' as u16);
        out
    }

    fn build_command_line(program: &Path, args: &[OsString]) -> Vec<u16> {
        let mut line = quote_win_arg(program.as_os_str());
        for arg in args {
            line.push(b' ' as u16);
            line.extend(quote_win_arg(arg.as_os_str()));
        }
        line.push(0);
        line
    }

    fn app_container_sid(name: &str) -> Result<OwnedAppContainerSid, i32> {
        let mutex_name = wide_str(&format!("Local\\{name}.profile"));
        // SAFETY: Valid NUL-terminated mutex name.
        let mutex = OwnedHandle::new(unsafe { CreateMutexW(ptr::null(), 0, mutex_name.as_ptr()) });
        let locked = mutex.as_ref().is_some_and(|m| {
            // SAFETY: Waiting on valid mutex handle owned by `m`.
            let waited = unsafe { WaitForSingleObject(m.raw(), 30_000) };
            waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED
        });

        let name_w = wide_str(name);
        let mut sid: PSID = ptr::null_mut();
        // SAFETY: `name_w` is NUL-terminated UTF-16; `sid` is wrapped in OwnedAppContainerSid on success.
        let mut hr = unsafe {
            CreateAppContainerProfile(
                name_w.as_ptr(),
                name_w.as_ptr(),
                name_w.as_ptr(),
                ptr::null(),
                0,
                &mut sid,
            )
        };
        if hr == HRESULT_ERROR_ALREADY_EXISTS {
            // SAFETY: Deriving SID for an existing AppContainer profile name.
            hr = unsafe { DeriveAppContainerSidFromAppContainerName(name_w.as_ptr(), &mut sid) };
        }
        if locked && let Some(m) = mutex.as_ref() {
            // SAFETY: Mutex was acquired above.
            unsafe { ReleaseMutex(m.raw()) };
        }
        if hr >= 0 && !sid.is_null() {
            Ok(OwnedAppContainerSid(sid))
        } else {
            Err(hr)
        }
    }

    fn file_access(mut access: u32) -> u32 {
        let mapping = GENERIC_MAPPING {
            GenericRead: FILE_GENERIC_READ,
            GenericWrite: FILE_GENERIC_WRITE,
            GenericExecute: FILE_GENERIC_EXECUTE,
            GenericAll: FILE_ALL_ACCESS,
        };
        // SAFETY: Both pointers are valid stack references.
        unsafe { MapGenericMask(&mut access, &mapping) };
        access
    }

    fn covered(acl: *mut ACL, sid: PSID, access: u32, any_package_counts: bool) -> bool {
        if acl.is_null() {
            return true;
        }
        let mut any_package = [0u8; SECURITY_MAX_SID_SIZE as usize];
        let mut size = any_package.len() as u32;
        let have_any_package = any_package_counts
            // SAFETY: `any_package` has SECURITY_MAX_SID_SIZE bytes.
            && unsafe {
                CreateWellKnownSid(
                    WinBuiltinAnyPackageSid,
                    ptr::null_mut(),
                    any_package.as_mut_ptr().cast(),
                    &mut size,
                ) != 0
            };
        let mut granted = 0u32;
        let mut denied = 0u32;
        // SAFETY: `acl` is a valid ACL returned by GetNamedSecurityInfoW.
        let count = unsafe { (*acl).AceCount };
        for i in 0..count {
            let mut ace: *mut c_void = ptr::null_mut();
            // SAFETY: `i < (*acl).AceCount`.
            if unsafe { GetAce(acl, u32::from(i), &mut ace) } == 0 || ace.is_null() {
                continue;
            }
            // SAFETY: Every ACE starts with ACE_HEADER.
            let header = unsafe { &*(ace.cast::<ACE_HEADER>()) };
            let ace_type = u32::from(header.AceType);
            let allows = ace_type == ACCESS_ALLOWED_ACE_TYPE;
            if (!allows && ace_type != ACCESS_DENIED_ACE_TYPE)
                || (u32::from(header.AceFlags) & INHERIT_ONLY_ACE) != 0
            {
                continue;
            }
            // SAFETY: ACCESS_ALLOWED_ACE and ACCESS_DENIED_ACE share Mask + SidStart layout.
            let entry = unsafe { &*(ace.cast::<ACCESS_ALLOWED_ACE>()) };
            let ace_sid: PSID = (&raw const entry.SidStart).cast_mut().cast();
            // SAFETY: `ace_sid`, `sid`, and `any_package` are valid SIDs.
            let matches = unsafe {
                EqualSid(ace_sid, sid) != 0
                    || (have_any_package && EqualSid(ace_sid, any_package.as_mut_ptr().cast()) != 0)
            };
            if !matches {
                continue;
            }
            let mask = file_access(entry.Mask);
            if allows {
                granted |= mask & !denied;
            } else {
                denied |= mask & !granted;
            }
        }
        (granted & access) == access
    }

    struct Grant {
        path: String,
        access: u32,
        folder: bool,
        any_package: bool,
    }

    fn grant_acl(container: PSID, g: &Grant) -> u32 {
        let mut any_package = [0u8; SECURITY_MAX_SID_SIZE as usize];
        let mut any_package_size = any_package.len() as u32;
        if g.any_package {
            // SAFETY: `any_package` has SECURITY_MAX_SID_SIZE bytes.
            let ok = unsafe {
                CreateWellKnownSid(
                    WinBuiltinAnyPackageSid,
                    ptr::null_mut(),
                    any_package.as_mut_ptr().cast(),
                    &mut any_package_size,
                )
            };
            if ok == 0 {
                // SAFETY: Calling GetLastError after failed CreateWellKnownSid.
                return unsafe { GetLastError() };
            }
        }
        let sid: PSID = if g.any_package {
            any_package.as_mut_ptr().cast()
        } else {
            container
        };
        let path_w = wide_str(&g.path);
        let mut current: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: Querying DACL of `path_w`; `sd` is freed via LocalFreeGuard.
        let read = unsafe {
            GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut current,
                ptr::null_mut(),
                &mut sd,
            )
        };
        if read != ERROR_SUCCESS {
            return read;
        }
        let _sd_guard = LocalFreeGuard(sd);
        let mapped = file_access(g.access);
        let writes = (g.access & (GENERIC_ALL | GENERIC_WRITE)) != 0;
        if covered(current, sid, mapped, !writes) {
            return ERROR_SUCCESS;
        }
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: mapped,
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: if g.folder {
                SUB_CONTAINERS_AND_OBJECTS_INHERIT
            } else {
                NO_INHERITANCE
            },
            Trustee: TRUSTEE_W {
                pMultipleTrustee: ptr::null_mut(),
                MultipleTrusteeOperation: 0,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                ptstrName: sid.cast(),
            },
        };
        let mut updated: *mut ACL = ptr::null_mut();
        // SAFETY: `entry` and `current` remain valid during SetEntriesInAclW; `updated` freed via LocalFreeGuard.
        let status = unsafe { SetEntriesInAclW(1, &entry, current, &mut updated) };
        let _acl_guard = LocalFreeGuard(updated.cast());
        if status != ERROR_SUCCESS {
            return status;
        }
        // SAFETY: Applying updated DACL to `path_w`.
        unsafe {
            SetNamedSecurityInfoW(
                path_w.as_ptr().cast_mut(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                updated,
                ptr::null(),
            )
        }
    }

    fn collect_grants(grants: &mut Vec<Grant>, paths: &[PathBuf], access: u32, any_package: bool) {
        for path in paths {
            let Ok(meta) = fs::symlink_metadata(path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            grants.push(Grant {
                path: native_path_string(path),
                access,
                folder: meta.is_dir(),
                any_package,
            });
        }
    }

    fn refusal(g: &Grant, error: u32) -> String {
        if error == ERROR_ACCESS_DENIED {
            format!("{} (this user can't change its permissions)", g.path)
        } else {
            format!("{} (error {error})", g.path)
        }
    }

    fn label_refusal(path: &str, error: u32) -> String {
        if error == ERROR_ACCESS_DENIED {
            format!("{path} (this user can't label it)")
        } else {
            format!("{path} (error {error})")
        }
    }

    fn private_desktop() -> Option<(OwnedDesktop, Vec<u16>)> {
        static MADE: AtomicU32 = AtomicU32::new(0);
        // SAFETY: GetCurrentProcessId is always safe to call.
        let pid = unsafe { GetCurrentProcessId() };
        let seq = MADE.fetch_add(1, Ordering::Relaxed) + 1;
        let base_name = format!("HikariSub.Agents.{pid}.{seq}");
        let user = current_user_sid_string()?;
        let sddl = wide_str(&format!("D:P(A;;GA;;;{user})S:(ML;;NW;;;LW)"));
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: Valid NUL-terminated SDDL string; `sd` freed via LocalFreeGuard.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        };
        if ok == 0 || sd.is_null() {
            return None;
        }
        let _sd_guard = LocalFreeGuard(sd);
        let attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let name_w = wide_str(&base_name);
        // SAFETY: `name_w` and `attrs` are valid for CreateDesktopW.
        let desktop = unsafe {
            CreateDesktopW(
                name_w.as_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                GENERIC_ALL,
                &attrs,
            )
        };
        if desktop.is_null() {
            return None;
        }
        let owned = OwnedDesktop(desktop);
        let mut station = [0u16; 256];
        let mut needed = 0u32;
        // SAFETY: Querying name of the current process window station into `station`.
        let got_station = unsafe {
            let winsta = GetProcessWindowStation();
            GetUserObjectInformationW(
                winsta.cast(),
                UOI_NAME,
                station.as_mut_ptr().cast(),
                (station.len() * std::mem::size_of::<u16>()) as u32,
                &mut needed,
            )
        };
        let full_name = if got_station != 0 {
            let len = station
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(station.len());
            let st = String::from_utf16_lossy(&station[..len]);
            wide_str(&format!("{st}\\{base_name}"))
        } else {
            name_w
        };
        Some((owned, full_name))
    }

    struct LowRightsFolderUsers {
        users: Mutex<BTreeMap<String, usize>>,
    }

    impl LowRightsFolderUsers {
        fn global() -> &'static Self {
            static INSTANCE: OnceLock<LowRightsFolderUsers> = OnceLock::new();
            INSTANCE.get_or_init(|| Self {
                users: Mutex::new(BTreeMap::new()),
            })
        }

        fn open(&self, path: &str) -> Result<(), u32> {
            let mut map = self.users.lock().unwrap_or_else(|e| e.into_inner());
            let key = path.to_ascii_lowercase();
            let count = map.entry(key.clone()).or_insert(0);
            if *count == 0
                && let Err(err) =
                    set_integrity_label(Path::new(path), IntegrityLabel::LowRightsMayWrite)
            {
                map.remove(&key);
                return Err(err);
            }
            *count += 1;
            Ok(())
        }

        fn close(&self, path: &str) {
            let mut map = self.users.lock().unwrap_or_else(|e| e.into_inner());
            let key = path.to_ascii_lowercase();
            let remove = match map.get_mut(&key) {
                Some(count) => {
                    *count = count.saturating_sub(1);
                    *count == 0
                }
                None => false,
            };
            if remove {
                map.remove(&key);
                let _ = set_integrity_label(Path::new(path), IntegrityLabel::LowRightsMayNotOpen);
            }
        }
    }

    fn agent_job(low_rights: bool) -> Option<OwnedHandle> {
        // SAFETY: Creating an unnamed Win32 Job Object.
        let job = OwnedHandle::new(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) })?;
        // SAFETY: Zeroed JOBOBJECT_EXTENDED_LIMIT_INFORMATION is a valid C struct.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if low_rights {
            limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        }
        // SAFETY: Setting extended limits on our valid Job Object handle.
        unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
        }
        if low_rights {
            let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
                UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
                    | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                    | JOB_OBJECT_UILIMIT_EXITWINDOWS
                    | JOB_OBJECT_UILIMIT_GLOBALATOMS
                    | JOB_OBJECT_UILIMIT_HANDLES
                    | JOB_OBJECT_UILIMIT_READCLIPBOARD
                    | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
                    | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
            };
            // SAFETY: Setting UI restrictions on our valid Job Object handle.
            unsafe {
                SetInformationJobObject(
                    job.raw(),
                    JobObjectBasicUIRestrictions,
                    (&raw const ui).cast(),
                    std::mem::size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
                );
            }
        }
        Some(job)
    }

    /// The end of a pipe the child inherits; the parent keeps the other.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ChildEnd {
        Read,
        Write,
    }

    fn create_inheritable_pipe(child_end: ChildEnd) -> io::Result<(OwnedHandle, OwnedHandle)> {
        let mut read_h: HANDLE = ptr::null_mut();
        let mut write_h: HANDLE = ptr::null_mut();
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: ptr::null_mut(),
            bInheritHandle: 1,
        };
        // SAFETY: Creating an anonymous pipe with valid out-pointers.
        if unsafe { CreatePipe(&mut read_h, &mut write_h, &sa, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let read_owned = OwnedHandle::new(read_h).ok_or_else(io::Error::last_os_error)?;
        let write_owned = OwnedHandle::new(write_h).ok_or_else(io::Error::last_os_error)?;
        let parent = match child_end {
            ChildEnd::Read => &write_owned,
            ChildEnd::Write => &read_owned,
        };
        // SAFETY: Clearing HANDLE_FLAG_INHERIT on the parent's end.
        if unsafe { SetHandleInformation(parent.raw(), HANDLE_FLAG_INHERIT, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((read_owned, write_owned))
    }

    fn drain_pipe(handle: OwnedHandle) -> JoinHandle<Vec<u8>> {
        thread::spawn(move || {
            let mut out = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let mut read = 0u32;
                // SAFETY: Reading from valid owned pipe handle into `chunk`.
                let ok = unsafe {
                    ReadFile(
                        handle.raw(),
                        chunk.as_mut_ptr(),
                        chunk.len() as u32,
                        &mut read,
                        ptr::null_mut(),
                    )
                };
                if ok == 0 || read == 0 {
                    break;
                }
                out.extend_from_slice(&chunk[..read as usize]);
            }
            out
        })
    }

    /// `NAME=value` entries sorted by name without case, as CreateProcessW wants them.
    fn environment_block(environment: &BTreeMap<String, String>) -> Vec<u16> {
        let mut entries: Vec<(&String, &String)> = environment.iter().collect();
        entries.sort_by_key(|(name, _)| name.to_uppercase());
        let mut block = Vec::new();
        for (name, value) in entries {
            block.extend(format!("{name}={value}").encode_utf16());
            block.push(0);
        }
        if block.is_empty() {
            block.push(0);
        }
        block.push(0);
        block
    }

    pub struct ChildInner {
        process: OwnedHandle,
        pid: u32,
        stdout_reader: Option<JoinHandle<Vec<u8>>>,
        stderr_reader: Option<JoinHandle<Vec<u8>>>,
    }

    impl ChildInner {
        pub fn id(&self) -> u32 {
            self.pid
        }

        pub fn kill_group(&self) {}

        pub fn wait(&mut self) -> io::Result<i32> {
            // SAFETY: Waiting indefinitely on owned process handle.
            let waited = unsafe { WaitForSingleObject(self.process.raw(), INFINITE) };
            if waited != WAIT_OBJECT_0 {
                return Err(io::Error::last_os_error());
            }
            let mut code = 0u32;
            // SAFETY: Querying exit code of terminated process handle.
            if unsafe { GetExitCodeProcess(self.process.raw(), &mut code) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(code as i32)
        }

        pub fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
            let ms = timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32;
            // SAFETY: Waiting up to `ms` ms on owned process handle.
            let waited = unsafe { WaitForSingleObject(self.process.raw(), ms) };
            if waited == WAIT_TIMEOUT {
                return Ok(None);
            }
            if waited != WAIT_OBJECT_0 {
                return Err(io::Error::last_os_error());
            }
            let mut code = 0u32;
            // SAFETY: Querying exit code of terminated process handle.
            if unsafe { GetExitCodeProcess(self.process.raw(), &mut code) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Some(code as i32))
        }

        pub fn wait_with_output(mut self, timeout: Duration) -> io::Result<SandboxOutput> {
            let Some(exit_code) = self.wait_timeout(timeout)? else {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "sandboxed child timed out",
                ));
            };
            let stdout = self
                .stdout_reader
                .take()
                .and_then(|t| t.join().ok())
                .unwrap_or_default();
            let stderr = self
                .stderr_reader
                .take()
                .and_then(|t| t.join().ok())
                .unwrap_or_default();
            Ok(SandboxOutput {
                exit_code,
                stdout,
                stderr,
            })
        }
    }

    pub fn system_coverage(_network: Network) -> Coverage {
        Coverage {
            files: true,
            network: true,
            missing: String::new(),
        }
    }

    pub struct LauncherInner {
        coverage: Coverage,
        container: Option<OwnedAppContainerSid>,
        container_sid_text: Option<String>,
        network: Network,
        low_rights_helper: Option<PathBuf>,
        writable: Vec<String>,
        desktop: Option<OwnedDesktop>,
        desktop_name: Option<Vec<u16>>,
        jobs: Vec<OwnedHandle>,
    }

    impl LauncherInner {
        pub fn new(profile: Option<Profile>) -> Self {
            let mut this = Self {
                coverage: Coverage::default(),
                container: None,
                container_sid_text: None,
                network: Network::None,
                low_rights_helper: None,
                writable: Vec::new(),
                desktop: None,
                desktop_name: None,
                jobs: Vec::new(),
            };
            let Some(profile) = profile else {
                this.coverage.missing = "started without a sandbox".to_owned();
                return this;
            };
            this.network = profile.network;
            if let Some(helper) = profile.low_rights_helper.as_ref() {
                this.start_low_rights(&profile, helper);
                return this;
            }
            let sid = match app_container_sid(&profile.name) {
                Ok(sid) => sid,
                Err(hr) => {
                    this.coverage.missing =
                        format!("the AppContainer couldn't be created (0x{:08x})", hr as u32);
                    return this;
                }
            };
            let mut text_ptr: *mut u16 = ptr::null_mut();
            // SAFETY: `sid` is a valid AppContainer SID; `text_ptr` is freed via LocalFreeGuard.
            if unsafe { ConvertSidToStringSidW(sid.raw(), &mut text_ptr) } != 0
                && !text_ptr.is_null()
            {
                let _guard = LocalFreeGuard(text_ptr.cast());
                // SAFETY: `text_ptr` is NUL-terminated UTF-16 returned by ConvertSidToStringSidW.
                let s = unsafe {
                    let mut len = 0usize;
                    while *text_ptr.add(len) != 0 {
                        len += 1;
                    }
                    String::from_utf16_lossy(std::slice::from_raw_parts(text_ptr, len))
                };
                this.container_sid_text = Some(s);
            }

            let mut grants = Vec::new();
            collect_grants(
                &mut grants,
                &profile.read_execute,
                GENERIC_READ | GENERIC_EXECUTE,
                true,
            );
            collect_grants(&mut grants, &profile.read, GENERIC_READ, false);
            collect_grants(&mut grants, &profile.read_write, GENERIC_ALL, false);

            let mut refused = Vec::new();
            for g in &grants {
                let err = grant_acl(sid.raw(), g);
                if err != ERROR_SUCCESS {
                    refused.push(refusal(g, err));
                }
            }
            this.container = Some(sid);
            this.coverage.files = true;
            this.coverage.network = true;
            if !refused.is_empty() {
                this.coverage.missing =
                    format!("access couldn't be granted to {}", refused.join(", "));
            }
            this
        }

        fn start_low_rights(&mut self, profile: &Profile, helper: &Path) {
            let native_helper = native_path_string(helper);
            self.low_rights_helper = Some(PathBuf::from(&native_helper));
            if !Path::new(&native_helper).is_file() {
                self.coverage.missing =
                    format!("HikariSub's low-rights helper is missing ({native_helper})");
                return;
            }
            let mut refused = Vec::new();
            for path in &profile.read_write {
                let Ok(meta) = fs::symlink_metadata(path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                let native = native_path_string(path);
                match LowRightsFolderUsers::global().open(&native) {
                    Ok(()) => self.writable.push(native),
                    Err(err) => refused.push(label_refusal(&native, err)),
                }
            }
            if let Some((desk, desk_name)) = private_desktop() {
                self.desktop = Some(desk);
                self.desktop_name = Some(desk_name);
            } else {
                // SAFETY: Calling GetLastError after failed CreateDesktopW.
                let err = unsafe { GetLastError() };
                refused.push(format!("a desktop of its own (error {err})"));
            }
            self.coverage.files = true;
            self.coverage.network = true;
            if !refused.is_empty() {
                self.coverage.missing =
                    format!("low rights couldn't be set up for {}", refused.join(", "));
            }
        }

        pub fn coverage(&self) -> &Coverage {
            &self.coverage
        }

        pub fn container_sid(&self) -> Option<&str> {
            self.container_sid_text.as_deref()
        }

        pub fn runs(&self, pid: u32) -> bool {
            // SAFETY: Opening process handle with query-limited access.
            let Some(proc_h) =
                OwnedHandle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
            else {
                return false;
            };
            self.jobs.iter().any(|job| {
                let mut inside = 0;
                // SAFETY: Both `proc_h` and `job` are valid owned handles.
                unsafe { IsProcessInJob(proc_h.raw(), job.raw(), &mut inside) != 0 && inside != 0 }
            })
        }

        pub fn spawn(&mut self, program: &Path, args: &[OsString]) -> io::Result<ChildInner> {
            let (out_read, out_write) = create_inheritable_pipe(ChildEnd::Write)?;
            let (err_read, err_write) = create_inheritable_pipe(ChildEnd::Write)?;
            let (process, pid) =
                self.create_process(program, args, None, out_write, err_write, None)?;
            Ok(ChildInner {
                process,
                pid,
                stdout_reader: Some(drain_pipe(out_read)),
                stderr_reader: Some(drain_pipe(err_read)),
            })
        }

        pub fn start_piped(
            &mut self,
            program: &Path,
            args: &[OsString],
            setup: &ChildSetup,
        ) -> io::Result<(ChildInner, [File; 3])> {
            let (in_read, in_write) = create_inheritable_pipe(ChildEnd::Read)?;
            let (out_read, out_write) = create_inheritable_pipe(ChildEnd::Write)?;
            let (err_read, err_write) = create_inheritable_pipe(ChildEnd::Write)?;
            let (process, pid) = self.create_process(
                program,
                args,
                Some(in_read),
                out_write,
                err_write,
                Some(setup),
            )?;
            Ok((
                ChildInner {
                    process,
                    pid,
                    stdout_reader: None,
                    stderr_reader: None,
                },
                [
                    in_write.into_file(),
                    out_read.into_file(),
                    err_read.into_file(),
                ],
            ))
        }

        fn create_process(
            &mut self,
            program: &Path,
            args: &[OsString],
            in_read: Option<OwnedHandle>,
            out_write: OwnedHandle,
            err_write: OwnedHandle,
            setup: Option<&ChildSetup>,
        ) -> io::Result<(OwnedHandle, u32)> {
            let job = agent_job(self.low_rights_helper.is_some());
            let job_raw: HANDLE = job.as_ref().map_or(ptr::null_mut(), OwnedHandle::raw);

            let mut internet_sid = [0u8; SECURITY_MAX_SID_SIZE as usize];
            let mut cap_entry = SID_AND_ATTRIBUTES {
                Sid: ptr::null_mut(),
                Attributes: 0,
            };
            let mut security = SECURITY_CAPABILITIES::default();
            let has_container = if let Some(container) = &self.container {
                security.AppContainerSid = container.raw();
                if self.network == Network::Any {
                    let mut size = internet_sid.len() as u32;
                    // SAFETY: `internet_sid` has SECURITY_MAX_SID_SIZE bytes.
                    if unsafe {
                        CreateWellKnownSid(
                            WinCapabilityInternetClientSid,
                            ptr::null_mut(),
                            internet_sid.as_mut_ptr().cast(),
                            &mut size,
                        ) != 0
                    } {
                        cap_entry.Sid = internet_sid.as_mut_ptr().cast();
                        cap_entry.Attributes = SE_GROUP_ENABLED as u32;
                        security.Capabilities = &mut cap_entry;
                        security.CapabilityCount = 1;
                    }
                }
                true
            } else {
                false
            };

            let inherited: Vec<HANDLE> = in_read
                .iter()
                .chain([&out_write, &err_write])
                .map(OwnedHandle::raw)
                .collect();
            let attr_count = u32::from(has_container) + u32::from(!job_raw.is_null()) + 1;

            let mut attr_list = if attr_count > 0 {
                Some(ProcThreadAttrList::new(attr_count)?)
            } else {
                None
            };

            if let Some(list) = attr_list.as_mut() {
                if has_container {
                    // SAFETY: `security`, `cap_entry`, and `internet_sid` stay alive past CreateProcessW.
                    if unsafe {
                        UpdateProcThreadAttribute(
                            list.as_mut_ptr(),
                            0,
                            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                            (&raw const security).cast(),
                            std::mem::size_of::<SECURITY_CAPABILITIES>(),
                            ptr::null_mut(),
                            ptr::null(),
                        )
                    } == 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                }
                if !job_raw.is_null() {
                    // SAFETY: `job_raw` stays alive past CreateProcessW.
                    if unsafe {
                        UpdateProcThreadAttribute(
                            list.as_mut_ptr(),
                            0,
                            PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                            (&raw const job_raw).cast(),
                            std::mem::size_of::<HANDLE>(),
                            ptr::null_mut(),
                            ptr::null(),
                        )
                    } == 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                }
                // SAFETY: `inherited` stays alive past CreateProcessW.
                if unsafe {
                    UpdateProcThreadAttribute(
                        list.as_mut_ptr(),
                        0,
                        PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                        inherited.as_ptr().cast(),
                        std::mem::size_of_val(inherited.as_slice()),
                        ptr::null_mut(),
                        ptr::null(),
                    )
                } == 0
                {
                    return Err(io::Error::last_os_error());
                }
            }

            let mut cmd_line = if let Some(helper) = &self.low_rights_helper {
                let mut child_cmd = build_command_line(program, args);
                child_cmd.pop();
                let mut full = quote_win_arg(helper.as_os_str());
                full.push(b' ' as u16);
                full.extend(child_cmd);
                full.push(0);
                full
            } else {
                build_command_line(program, args)
            };

            let mut startup = STARTUPINFOEXW::default();
            startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.StartupInfo.hStdInput = in_read
                .as_ref()
                .map_or(INVALID_HANDLE_VALUE, OwnedHandle::raw);
            startup.StartupInfo.hStdOutput = out_write.raw();
            startup.StartupInfo.hStdError = err_write.raw();
            if let Some(desk_name) = self.desktop_name.as_mut() {
                startup.StartupInfo.lpDesktop = desk_name.as_mut_ptr();
            }
            if let Some(list) = attr_list.as_mut() {
                startup.lpAttributeList = list.as_mut_ptr();
            }

            let mut pi = PROCESS_INFORMATION::default();
            let mut flags = if attr_list.is_some() {
                EXTENDED_STARTUPINFO_PRESENT
            } else {
                0
            };
            let environment = setup.map(|s| environment_block(&s.environment));
            let folder = setup
                .and_then(|s| s.working_directory.as_ref())
                .map(|dir| wide_str(&native_path_string(dir)));
            if setup.is_some() {
                flags |= CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW;
            }
            // SAFETY: All pointers in `startup`, `attr_list`, `environment` and `folder` remain live across CreateProcessW.
            let ok = unsafe {
                CreateProcessW(
                    ptr::null(),
                    cmd_line.as_mut_ptr(),
                    ptr::null(),
                    ptr::null(),
                    1,
                    flags,
                    environment
                        .as_ref()
                        .map_or(ptr::null(), |block| block.as_ptr().cast()),
                    folder.as_ref().map_or(ptr::null(), |dir| dir.as_ptr()),
                    &raw const startup.StartupInfo,
                    &mut pi,
                )
            };
            drop(in_read);
            drop(out_write);
            drop(err_write);
            drop(attr_list);
            if ok == 0 {
                let error = io::Error::last_os_error();
                let fixed_address =
                    error.raw_os_error() == Some(ERROR_ILLEGAL_DLL_RELOCATION as i32);
                return Err(if has_container && fixed_address {
                    io::Error::new(io::ErrorKind::Unsupported, NOT_RELOCATABLE)
                } else {
                    error
                });
            }
            let _thread_guard = OwnedHandle::new(pi.hThread);
            let proc_guard = OwnedHandle::new(pi.hProcess).ok_or_else(io::Error::last_os_error)?;
            if let Some(j) = job {
                self.jobs.push(j);
            }
            Ok((proc_guard, pi.dwProcessId))
        }

        pub fn kill_tree(&mut self) {
            for job in self.jobs.drain(..) {
                // SAFETY: Terminating all processes in our owned Job Object before Drop closes it.
                unsafe { TerminateJobObject(job.raw(), 1) };
            }
        }
    }

    impl Drop for LauncherInner {
        fn drop(&mut self) {
            self.kill_tree();
            for path in &self.writable {
                LowRightsFolderUsers::global().close(path);
            }
        }
    }

    fn well_known_sid(sid_type: WELL_KNOWN_SID_TYPE) -> Option<Vec<u8>> {
        let mut sid = vec![0u8; SECURITY_MAX_SID_SIZE as usize];
        let mut size = sid.len() as u32;
        // SAFETY: `sid` has SECURITY_MAX_SID_SIZE bytes.
        if unsafe {
            CreateWellKnownSid(
                sid_type,
                ptr::null_mut(),
                sid.as_mut_ptr().cast(),
                &mut size,
            )
        } == 0
        {
            return None;
        }
        sid.truncate(size as usize);
        Some(sid)
    }

    fn set_owned_by_user(token: HANDLE) -> bool {
        let mut size = 0u32;
        // SAFETY: First call queries required buffer length for TokenUser.
        unsafe { GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut size) };
        if size == 0 {
            return false;
        }
        let mut user_buf = vec![0u64; (size as usize).div_ceil(std::mem::size_of::<u64>())];
        // SAFETY: `user_buf` is 8-byte aligned and holds at least `size` bytes as reported by GetTokenInformation.
        if unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                user_buf.as_mut_ptr().cast(),
                size,
                &mut size,
            )
        } == 0
        {
            return false;
        }
        // SAFETY: `user_buf` is 8-byte aligned and holds a valid TOKEN_USER structure.
        let user_sid = unsafe { (*(user_buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
        let Some(mut system_sid) = well_known_sid(WinLocalSystemSid) else {
            return false;
        };
        // SAFETY: `user_sid` is valid inside `user_buf`.
        let user_len = unsafe { GetLengthSid(user_sid) } as usize;
        let acl_size = std::mem::size_of::<ACL>()
            + 2 * std::mem::size_of::<ACCESS_ALLOWED_ACE>()
            + user_len
            + system_sid.len();
        let mut acl_buf = vec![0u32; acl_size.div_ceil(std::mem::size_of::<u32>())];
        let acl = acl_buf.as_mut_ptr().cast::<ACL>();
        // SAFETY: `acl_buf` is 4-byte aligned with enough space for the ACL header and both allow ACEs.
        let acl_ok = unsafe {
            InitializeAcl(acl, acl_size as u32, ACL_REVISION) != 0
                && AddAccessAllowedAce(acl, ACL_REVISION, GENERIC_ALL, user_sid) != 0
                && AddAccessAllowedAce(
                    acl,
                    ACL_REVISION,
                    GENERIC_ALL,
                    system_sid.as_mut_ptr().cast(),
                ) != 0
        };
        if !acl_ok {
            return false;
        }
        let owner = TOKEN_OWNER { Owner: user_sid };
        let dacl = TOKEN_DEFAULT_DACL { DefaultDacl: acl };
        // SAFETY: `owner` and `dacl` point to live buffers for the duration of SetTokenInformation.
        unsafe {
            SetTokenInformation(
                token,
                TokenOwner,
                (&raw const owner).cast(),
                std::mem::size_of::<TOKEN_OWNER>() as u32,
            ) != 0
                && SetTokenInformation(
                    token,
                    TokenDefaultDacl,
                    (&raw const dacl).cast(),
                    std::mem::size_of::<TOKEN_DEFAULT_DACL>() as u32,
                ) != 0
        }
    }

    fn make_low_rights_token() -> Option<OwnedHandle> {
        let mut self_raw: HANDLE = ptr::null_mut();
        // SAFETY: Opening current process token with valid out-pointer.
        if unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT,
                &mut self_raw,
            )
        } == 0
        {
            return None;
        }
        let self_token = OwnedHandle::new(self_raw)?;
        let mut groups: Vec<Vec<u8>> = [
            WinBuiltinAdministratorsSid,
            WinBuiltinPowerUsersSid,
            WinBuiltinAccountOperatorsSid,
            WinBuiltinSystemOperatorsSid,
            WinBuiltinBackupOperatorsSid,
            WinBuiltinPrintOperatorsSid,
            WinBuiltinNetworkConfigurationOperatorsSid,
        ]
        .into_iter()
        .filter_map(well_known_sid)
        .collect();
        let deny_only: Vec<SID_AND_ATTRIBUTES> = groups
            .iter_mut()
            .map(|sid| SID_AND_ATTRIBUTES {
                Sid: sid.as_mut_ptr().cast(),
                Attributes: 0,
            })
            .collect();
        let mut new_raw: HANDLE = ptr::null_mut();
        // SAFETY: `deny_only` references `groups` which remain live across CreateRestrictedToken.
        let made = unsafe {
            CreateRestrictedToken(
                self_token.raw(),
                DISABLE_MAX_PRIVILEGE,
                deny_only.len() as u32,
                deny_only.as_ptr(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                &mut new_raw,
            )
        };
        if made == 0 {
            return None;
        }
        let token = OwnedHandle::new(new_raw)?;
        let low = well_known_sid(WinLowLabelSid)?;
        if !set_owned_by_user(token.raw()) {
            return None;
        }
        let header_size = std::mem::size_of::<TOKEN_MANDATORY_LABEL>();
        let total_size = header_size + low.len();
        let mut label_buf = vec![0u64; total_size.div_ceil(std::mem::size_of::<u64>())];
        let base_ptr = label_buf.as_mut_ptr().cast::<u8>();
        // SAFETY: `label_buf` is 8-byte aligned and holds `header_size + low.len()` contiguous bytes.
        unsafe {
            let sid_ptr = base_ptr.add(header_size);
            ptr::copy_nonoverlapping(low.as_ptr(), sid_ptr, low.len());
            let label = TOKEN_MANDATORY_LABEL {
                Label: SID_AND_ATTRIBUTES {
                    Sid: sid_ptr.cast(),
                    Attributes: SE_GROUP_INTEGRITY as u32,
                },
            };
            ptr::write(base_ptr.cast::<TOKEN_MANDATORY_LABEL>(), label);
        }
        // SAFETY: `label_buf` holds TOKEN_MANDATORY_LABEL followed contiguously by the Low SID bytes.
        let set_label = unsafe {
            SetTokenInformation(
                token.raw(),
                TokenIntegrityLevel,
                label_buf.as_ptr().cast(),
                total_size as u32,
            )
        };
        if set_label == 0 {
            return None;
        }
        Some(token)
    }

    fn command_after_own_exe() -> Vec<u16> {
        // SAFETY: GetCommandLineW returns a NUL-terminated UTF-16 string owned by the process.
        let mut ptr = unsafe { GetCommandLineW() };
        if ptr.is_null() {
            return Vec::new();
        }
        // SAFETY: Walking until NUL terminator of process command line.
        unsafe {
            if *ptr == b'"' as u16 {
                ptr = ptr.add(1);
                while *ptr != 0 && *ptr != b'"' as u16 {
                    ptr = ptr.add(1);
                }
                if *ptr != 0 {
                    ptr = ptr.add(1);
                }
            } else {
                while *ptr != 0 && *ptr != b' ' as u16 && *ptr != b'\t' as u16 {
                    ptr = ptr.add(1);
                }
            }
            while *ptr == b' ' as u16 || *ptr == b'\t' as u16 {
                ptr = ptr.add(1);
            }
            let mut out = Vec::new();
            while *ptr != 0 {
                out.push(*ptr);
                ptr = ptr.add(1);
            }
            out
        }
    }

    // SAFETY: Win32 console control handler signature required by SetConsoleCtrlHandler.
    unsafe extern "system" fn let_command_answer(_ctrl_type: u32) -> i32 {
        1
    }

    fn refuse(step: &str) -> i32 {
        // SAFETY: Reading thread-local Win32 last error code.
        let err = unsafe { GetLastError() };
        eprintln!("hikarisub-confine: {step} failed ({err})");
        CONFINE_REFUSED
    }

    pub fn run_confine_helper() -> i32 {
        let mut command = command_after_own_exe();
        if command.is_empty() {
            // SAFETY: Setting thread-local Win32 last error code before reporting refusal.
            unsafe { SetLastError(ERROR_BAD_ARGUMENTS) };
            return refuse("reading the command line");
        }
        command.push(0);
        let Some(token) = make_low_rights_token() else {
            return refuse("making the low-rights token");
        };

        let mut handles: Vec<HANDLE> = Vec::new();
        for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: Querying and marking standard handle inheritable if valid.
            let h = unsafe { GetStdHandle(which) };
            if !h.is_null() && h != INVALID_HANDLE_VALUE {
                // SAFETY: Valid non-null standard handle.
                let ok =
                    unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
                if ok != 0 && !handles.contains(&h) {
                    handles.push(h);
                }
            }
        }
        let mut attr_list = if !handles.is_empty() {
            let mut list = match ProcThreadAttrList::new(1) {
                Ok(list) => list,
                Err(_) => return refuse("listing the standard handles"),
            };
            // SAFETY: `handles` stays alive past CreateProcessAsUserW.
            if unsafe {
                UpdateProcThreadAttribute(
                    list.as_mut_ptr(),
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                    handles.as_ptr().cast(),
                    handles.len() * std::mem::size_of::<HANDLE>(),
                    ptr::null_mut(),
                    ptr::null(),
                )
            } == 0
            {
                return refuse("listing the standard handles");
            }
            Some(list)
        } else {
            None
        };
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = if attr_list.is_some() {
            std::mem::size_of::<STARTUPINFOEXW>() as u32
        } else {
            std::mem::size_of::<STARTUPINFOW>() as u32
        };
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        // SAFETY: Fetching current process standard handles for child inheritance.
        unsafe {
            startup.StartupInfo.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
            startup.StartupInfo.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
            startup.StartupInfo.hStdError = GetStdHandle(STD_ERROR_HANDLE);
        }
        if let Some(list) = attr_list.as_mut() {
            startup.lpAttributeList = list.as_mut_ptr();
        }
        let creation_flags = if attr_list.is_some() {
            EXTENDED_STARTUPINFO_PRESENT
        } else {
            0
        };
        let mut pi = PROCESS_INFORMATION::default();
        // SAFETY: `token`, `command`, `startup`, `attr_list`, and `handles` remain valid across the call.
        let started = unsafe {
            CreateProcessAsUserW(
                token.raw(),
                ptr::null(),
                command.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                i32::from(!handles.is_empty()),
                creation_flags,
                ptr::null(),
                ptr::null(),
                &raw const startup.StartupInfo,
                &mut pi,
            )
        };
        drop(attr_list);
        drop(token);
        if started == 0 {
            return refuse("starting the command");
        }
        let _thread_guard = OwnedHandle::new(pi.hThread);
        let Some(proc_guard) = OwnedHandle::new(pi.hProcess) else {
            return refuse("starting the command");
        };
        // SAFETY: Installing a process-wide console control handler function.
        unsafe { SetConsoleCtrlHandler(Some(let_command_answer), 1) };
        // SAFETY: Waiting for the confined child process to exit.
        unsafe { WaitForSingleObject(proc_guard.raw(), INFINITE) };
        let mut code = CONFINE_REFUSED as u32;
        // SAFETY: Reading exit code of the terminated child process.
        unsafe { GetExitCodeProcess(proc_guard.raw(), &mut code) };
        code as i32
    }

    pub fn probe_low_integrity() -> (bool, i64) {
        let mut token_raw: HANDLE = ptr::null_mut();
        // SAFETY: Opening current process token with TOKEN_QUERY.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token_raw) } == 0 {
            return (false, 0);
        }
        let Some(token) = OwnedHandle::new(token_raw) else {
            return (false, 0);
        };
        let mut buf = [0u64; 32];
        let mut size = 0u32;
        // SAFETY: `buf` is 8-byte aligned and 256 bytes, large enough for TOKEN_MANDATORY_LABEL + integrity SID.
        if unsafe {
            GetTokenInformation(
                token.raw(),
                TokenIntegrityLevel,
                buf.as_mut_ptr().cast(),
                std::mem::size_of_val(&buf) as u32,
                &mut size,
            )
        } == 0
        {
            return (false, 0);
        }
        // SAFETY: `buf` is 8-byte aligned and holds a valid TOKEN_MANDATORY_LABEL.
        let sid = unsafe { (*(buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>())).Label.Sid };
        if sid.is_null() {
            return (false, 0);
        }
        // SAFETY: `sid` is a valid integrity SID inside `buf`.
        let count = unsafe { *GetSidSubAuthorityCount(sid) };
        if count == 0 {
            return (false, 0);
        }
        // SAFETY: `count >= 1` so `count - 1` is a valid sub-authority index.
        let level = unsafe { *GetSidSubAuthority(sid, u32::from(count - 1)) };
        (level == SECURITY_MANDATORY_LOW_RID as u32, i64::from(level))
    }

    pub fn probe_own_desktop() -> (bool, i64) {
        let mut name = [0u16; 256];
        let mut needed = 0u32;
        // SAFETY: Querying desktop name of the current thread desktop into `name`.
        let ok = unsafe {
            let desk = GetThreadDesktop(GetCurrentThreadId());
            GetUserObjectInformationW(
                desk.cast(),
                UOI_NAME,
                name.as_mut_ptr().cast(),
                (name.len() * std::mem::size_of::<u16>()) as u32,
                &mut needed,
            )
        };
        // SAFETY: Reading last error immediately after GetUserObjectInformationW.
        let err = unsafe { GetLastError() };
        let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let text = String::from_utf16_lossy(&name[..len]);
        (
            ok != 0 && text.starts_with("HikariSub.Agents."),
            i64::from(err),
        )
    }

    /// Returns whether `path`'s DACL contains an allow ACE matching `sid_text`.
    pub fn has_allow_ace_for_sid(path: &Path, sid_text: &str) -> bool {
        let sid_w = wide_str(sid_text);
        let mut sid: PSID = ptr::null_mut();
        // SAFETY: Valid NUL-terminated SID string; `sid` is freed via LocalFreeGuard.
        if unsafe { ConvertStringSidToSidW(sid_w.as_ptr(), &mut sid) } == 0 || sid.is_null() {
            return false;
        }
        let _sid_guard = LocalFreeGuard(sid);
        let path_w = wide_os(Path::new(&native_path_string(path)).as_os_str());
        let mut acl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: Querying DACL of `path_w`; `sd` freed via LocalFreeGuard.
        let status = unsafe {
            GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut acl,
                ptr::null_mut(),
                &mut sd,
            )
        };
        if status != ERROR_SUCCESS || acl.is_null() {
            return false;
        }
        let _sd_guard = LocalFreeGuard(sd);
        // SAFETY: `acl` is a valid ACL inside `sd`.
        let count = unsafe { (*acl).AceCount };
        for i in 0..count {
            let mut ace: *mut c_void = ptr::null_mut();
            // SAFETY: `i < (*acl).AceCount`.
            if unsafe { GetAce(acl, u32::from(i), &mut ace) } == 0 || ace.is_null() {
                continue;
            }
            // SAFETY: Every ACE starts with ACE_HEADER.
            let ace_type = u32::from(unsafe { (*(ace.cast::<ACE_HEADER>())).AceType });
            if ace_type != ACCESS_ALLOWED_ACE_TYPE {
                continue;
            }
            // SAFETY: `ace_type == ACCESS_ALLOWED_ACE_TYPE` guarantees ACCESS_ALLOWED_ACE layout.
            let entry = unsafe { &*(ace.cast::<ACCESS_ALLOWED_ACE>()) };
            let ace_sid: PSID = (&raw const entry.SidStart).cast_mut().cast();
            // SAFETY: Both SIDs are valid.
            if unsafe { EqualSid(ace_sid, sid) != 0 } {
                return true;
            }
        }
        false
    }

    /// Replaces `path`'s DACL with a protected DACL parsed from `sddl`.
    pub fn set_protected_dacl(path: &Path, sddl: &str) -> bool {
        let sddl_w = wide_str(sddl);
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: Valid NUL-terminated SDDL string; `sd` freed via LocalFreeGuard.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        } == 0
            || sd.is_null()
        {
            return false;
        }
        let _sd_guard = LocalFreeGuard(sd);
        let mut present = 0;
        let mut defaulted = 0;
        let mut acl: *mut ACL = ptr::null_mut();
        // SAFETY: `sd` is a valid security descriptor allocated above.
        if unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut acl, &mut defaulted) } == 0 {
            return false;
        }
        let path_w = wide_os(Path::new(&native_path_string(path)).as_os_str());
        // SAFETY: Applying protected DACL to `path_w` while `sd` stays alive.
        unsafe {
            SetNamedSecurityInfoW(
                path_w.as_ptr().cast_mut(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                acl,
                ptr::null(),
            ) == ERROR_SUCCESS
        }
    }

    /// Grants an inheritable allow ACE for `sid_text` on `path`.
    pub fn grant_allow_ace_for_sid(path: &Path, sid_text: &str, access: u32) -> bool {
        let sid_w = wide_str(sid_text);
        let mut sid: PSID = ptr::null_mut();
        // SAFETY: Valid NUL-terminated SID string; `sid` freed via LocalFreeGuard.
        if unsafe { ConvertStringSidToSidW(sid_w.as_ptr(), &mut sid) } == 0 || sid.is_null() {
            return false;
        }
        let _sid_guard = LocalFreeGuard(sid);
        let path_w = wide_os(Path::new(&native_path_string(path)).as_os_str());
        let mut current: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: Reading current DACL of `path_w`; `sd` freed via LocalFreeGuard.
        if unsafe {
            GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut current,
                ptr::null_mut(),
                &mut sd,
            )
        } != ERROR_SUCCESS
        {
            return false;
        }
        let _sd_guard = LocalFreeGuard(sd);
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: access,
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
            Trustee: TRUSTEE_W {
                pMultipleTrustee: ptr::null_mut(),
                MultipleTrusteeOperation: 0,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                ptstrName: sid.cast(),
            },
        };
        let mut updated: *mut ACL = ptr::null_mut();
        // SAFETY: `entry` and `current` remain valid during SetEntriesInAclW; `updated` freed via LocalFreeGuard.
        if unsafe { SetEntriesInAclW(1, &entry, current, &mut updated) } != ERROR_SUCCESS {
            return false;
        }
        let _acl_guard = LocalFreeGuard(updated.cast());
        // SAFETY: Writing updated DACL to `path_w`.
        unsafe {
            SetNamedSecurityInfoW(
                path_w.as_ptr().cast_mut(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                updated,
                ptr::null(),
            ) == ERROR_SUCCESS
        }
    }
}

//! How HikariSub starts each agent: its program, sandbox, private folders and tools channel.

use super::guards::{AcpChannel, AcpGuard, CodexGuard, validate_claude_arguments};
use super::{AgentSpec, ChannelAddress, TokenFileLease};
use crate::mcp_bridge::MCP_TOKEN_VARIABLE;
use crate::providers::KeyStore;
use crate::sandbox::{SandboxLauncher, SandboxProfile, low_rights_helper_beside};
use crate::signin::CodexLease;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const CODEX_TOOL_TIMEOUT_SECONDS: u32 = 24 * 60 * 60;

/// A path as this system's programs write it.
pub(super) fn native(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('/', "\\")
    } else {
        text.into_owned()
    }
}

fn installed(program: &Path) -> PathBuf {
    let resolved = fs::canonicalize(program).unwrap_or_else(|_| program.to_path_buf());
    // Windows resolves to `\\?\C:\…`, which many programs can't start from.
    match resolved.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(plain) if !plain.starts_with("UNC\\") => PathBuf::from(plain),
        _ => resolved,
    }
}

fn folder_of(program: &Path) -> PathBuf {
    program.parent().unwrap_or(program).to_path_buf()
}

fn make_folder(folder: &Path) {
    if let Err(e) = fs::create_dir_all(folder) {
        eprintln!(
            "warning: an agent's folder {} can't be made: {e}",
            folder.display()
        );
    }
}

fn private_temporary(work: &Path) -> BTreeMap<String, String> {
    let temporary = work.join("tmp");
    make_folder(&temporary);
    ["TMPDIR", "TEMP", "TMP"]
        .map(|name| (name.to_owned(), native(&temporary)))
        .into()
}

fn is_cmd(program: &Path) -> bool {
    program
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("cmd"))
}

fn is_script(program: &Path) -> bool {
    let mut start = [0; 2];
    fs::File::open(program)
        .and_then(|mut file| file.read_exact(&mut start))
        .is_ok_and(|()| &start == b"#!")
}

fn is_executable(program: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(program).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        program.is_file()
    }
}

fn claude_binary(program: &Path) -> PathBuf {
    if is_cmd(program) {
        let native =
            folder_of(program).join("node_modules/@anthropic-ai/claude-code/bin/claude.exe");
        if native.is_file() {
            return installed(&native);
        }
    }
    installed(program)
}

/// The native Codex behind `program`: npm's launcher runs
/// `<@openai>/codex-<platform>/vendor/<target>/bin/codex`, or `codex/vendor/…` in older packages.
fn codex_binary(program: &Path) -> Option<PathBuf> {
    let found = installed(program);
    let packages = if is_cmd(program) {
        folder_of(program).join("node_modules/@openai")
    } else if is_script(&found) {
        found.ancestors().nth(3)?.to_path_buf()
    } else {
        return found.is_file().then_some(found);
    };
    let name = if cfg!(windows) { "codex.exe" } else { "codex" };
    folders_in(&packages)
        .into_iter()
        .filter(|package| {
            let name = package.file_name().unwrap_or_default().to_string_lossy();
            name == "codex" || name.starts_with("codex-")
        })
        .flat_map(|package| folders_in(&package.join("vendor")))
        .map(|target| target.join("bin").join(name))
        .find(|binary| is_executable(binary))
        .map(|binary| installed(&binary))
}

fn folders_in(folder: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    folders
}

fn no_arguments(agent: &'static str) -> super::ArgValidator {
    Arc::new(move |arguments| {
        if arguments.is_empty() {
            Ok(())
        } else {
            Err(format!("{agent} takes no arguments from the sidecar"))
        }
    })
}

/// Claude Code at `program` with only its own state writable: `<home>/.claude`,
/// `<home>/.claude.json` and `work`.
pub fn claude_agent(
    program: impl AsRef<Path>,
    home: impl AsRef<Path>,
    work: impl Into<PathBuf>,
) -> AgentSpec {
    let (home, work) = (home.as_ref(), work.into());
    let program = claude_binary(program.as_ref());
    // On Windows every AppContainer gets what one is granted, and npm's folder is shared.
    let read_execute = if cfg!(windows) {
        program.clone()
    } else {
        folder_of(&program)
    };
    let mut environment = private_temporary(&work);
    environment.insert(
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".to_owned(),
        "1".to_owned(),
    );
    AgentSpec {
        program,
        environment,
        allowed_env: [
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_AGENT_SDK_VERSION",
            "CLAUDE_CODE_SDK_READS_SESSION_STATE",
            "CLAUDE_CODE_SDK_READS_STARTUP_MARKS",
        ]
        .map(str::to_owned)
        .into(),
        sandbox: Some(SandboxProfile {
            name: "HikariSub.AI.Claude".to_owned(),
            read_execute: vec![read_execute],
            read_write: vec![
                home.join(".claude"),
                home.join(".claude.json"),
                work.clone(),
            ],
            network: true,
            ..SandboxProfile::default()
        }),
        working_directory: Some(work),
        validate_arguments: Some(Arc::new(validate_claude_arguments)),
        ..AgentSpec::default()
    }
}

/// Codex app-server behind `program`, which may be npm's launcher, with Hikari's own `CODEX_HOME`,
/// signed in through `lease` and given Hikari's tools on a private MCP channel, reached through
/// `bridge` where the channel is a pipe. `None` when no native binary is found.
pub fn codex_agent<K: KeyStore + Send + 'static>(
    program: impl AsRef<Path>,
    codex_home: impl Into<PathBuf>,
    work: impl Into<PathBuf>,
    lease: Arc<CodexLease<K>>,
    bridge: impl Into<PathBuf>,
) -> Option<AgentSpec> {
    let program = codex_binary(program.as_ref())?;
    let (codex_home, work, bridge) = (codex_home.into(), work.into(), bridge.into());
    make_folder(&codex_home);
    let mut read_execute = vec![folder_of(&program)];
    if ChannelAddress::IS_PIPE {
        read_execute.push(folder_of(&bridge));
    }
    let mut environment = private_temporary(&work);
    environment.insert("CODEX_HOME".to_owned(), native(&codex_home));
    let release = Arc::clone(&lease);
    Some(AgentSpec {
        arguments: [
            "app-server",
            "-c",
            "features.multi_agent=false",
            "-c",
            "features.multi_agent_v2=false",
        ]
        .map(str::to_owned)
        .into(),
        environment,
        sandbox: Some(SandboxProfile {
            name: "HikariSub.AI.Codex".to_owned(),
            read_execute,
            read_write: vec![codex_home, work.clone()],
            network: true,
            low_rights_helper: low_rights_helper_beside(&bridge),
            ..SandboxProfile::default()
        }),
        program,
        working_directory: Some(work),
        validate_arguments: Some(no_arguments("Codex")),
        guard: Some(Arc::new(|| Box::new(CodexGuard::default()))),
        channel_arguments: Some(Arc::new(move |address| {
            codex_channel_arguments(address, &bridge)
        })),
        before: Some(Arc::new(move || lease.acquire())),
        after: Some(Arc::new(move || release.release())),
        ..AgentSpec::default()
    })
}

fn codex_channel_arguments(address: &ChannelAddress, bridge: &Path) -> Vec<String> {
    let token = toml_string(MCP_TOKEN_VARIABLE);
    let mut settings = match address {
        ChannelAddress::Url(url) => vec![
            format!("url={}", toml_string(url)),
            format!("bearer_token_env_var={token}"),
        ],
        ChannelAddress::Pipe(name) => vec![
            format!("command={}", toml_string(&native(bridge))),
            format!(r#"args=["--mcp","--channel",{}]"#, toml_string(name)),
            format!("env_vars=[{token}]"),
        ],
    };
    settings.push(r#"default_tools_approval_mode="approve""#.to_owned());
    settings.push(format!("tool_timeout_sec={CODEX_TOOL_TIMEOUT_SECONDS}"));
    settings
        .into_iter()
        .flat_map(|setting| ["-c".to_owned(), format!("mcp_servers.hikari.{setting}")])
        .collect()
}

fn toml_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// An ACP agent: `program arguments`, writing only to `state` and `work`, reaching Hikari's tools
/// through `bridge` when it has no HTTP MCP.
pub fn acp_agent(
    program: impl AsRef<Path>,
    arguments: Vec<String>,
    state: Vec<PathBuf>,
    work: impl Into<PathBuf>,
    bridge: impl Into<PathBuf>,
) -> AgentSpec {
    let program = installed(program.as_ref());
    let (work, bridge) = (work.into(), bridge.into());
    let bridge_folder = folder_of(&bridge);
    for folder in state.iter().chain([&work]) {
        make_folder(folder);
    }
    let environment = private_temporary(&work);
    let mut read_write = state;
    read_write.push(work.clone());
    AgentSpec {
        arguments,
        environment,
        sandbox: Some(SandboxProfile {
            name: "HikariSub.AI.Acp".to_owned(),
            read_execute: vec![
                folder_of(&program),
                folder_of(&bridge_folder).join("lib"),
                bridge_folder,
            ],
            read_write,
            network: true,
            low_rights_helper: low_rights_helper_beside(&bridge),
            ..SandboxProfile::default()
        }),
        program,
        working_directory: Some(work.clone()),
        validate_arguments: Some(no_arguments("An ACP agent")),
        channel_guard: Some(Arc::new(move |address, token| {
            Box::new(AcpGuard::new(AcpChannel {
                address: address.clone(),
                token: token.to_owned(),
                bridge: bridge.clone(),
                work: work.clone(),
            }))
        })),
        ..AgentSpec::default()
    }
}

fn named(mut spec: AgentSpec, name: &str) -> AgentSpec {
    if let Some(sandbox) = &mut spec.sandbox {
        sandbox.name = name.to_owned();
    }
    spec
}

/// OpenCode's `opencode acp`, writing only to its own XDG folders under `home` and to `work`.
pub fn open_code_agent(
    program: impl AsRef<Path>,
    home: impl AsRef<Path>,
    work: impl Into<PathBuf>,
    bridge: impl Into<PathBuf>,
) -> AgentSpec {
    let state = [
        ".config/opencode",
        ".local/share/opencode",
        ".cache/opencode",
        ".local/state/opencode",
    ]
    .map(|folder| home.as_ref().join(folder))
    .into();
    named(
        acp_agent(program, vec!["acp".to_owned()], state, work, bridge),
        "HikariSub.AI.OpenCode",
    )
}

/// One of the user's own ACP agents, writing only to its private `folder`, which is its home too.
pub fn custom_acp_agent(
    program: impl AsRef<Path>,
    arguments: Vec<String>,
    folder: impl Into<PathBuf>,
    bridge: impl Into<PathBuf>,
) -> AgentSpec {
    let folder = folder.into();
    let home = folder.join("home");
    make_folder(&home);
    let work = folder.join("work");
    let mut spec = acp_agent(program, arguments, vec![folder], work, bridge);
    spec.environment.insert("HOME".to_owned(), native(&home));
    spec
}

pub fn antigravity_arguments(profile: &Path) -> Vec<String> {
    vec![
        "acp".to_owned(),
        "--gemini-dir".to_owned(),
        native(&profile.join("gemini")),
        "--app-data-dir".to_owned(),
        "app-data".to_owned(),
        "--disable-telemetry".to_owned(),
        "--include-default-customizations=false".to_owned(),
    ]
}

/// Antigravity's `agy acp`, keeping everything it writes under `profile` and signed in through
/// `lease`.
pub fn antigravity_agent<K: KeyStore + Send + 'static>(
    program: impl AsRef<Path>,
    profile: impl Into<PathBuf>,
    bridge: impl Into<PathBuf>,
    lease: Option<Arc<TokenFileLease<K>>>,
) -> AgentSpec {
    let profile = profile.into();
    let home = profile.join("home");
    for folder in [&profile, &profile.join("gemini/app-data"), &home] {
        make_user_only_folder(folder);
        if let Some(lease) = &lease {
            lease.keep_private(folder);
        }
    }
    let arguments = antigravity_arguments(&profile);
    let work = profile.join("work");
    let mut spec = named(
        acp_agent(program, arguments, vec![profile], work, bridge),
        "HikariSub.AI.Antigravity",
    );
    spec.environment.insert("HOME".to_owned(), native(&home));
    if let Some(lease) = lease {
        let release = Arc::clone(&lease);
        spec.before = Some(Arc::new(move || lease.acquire()));
        spec.after = Some(Arc::new(move || release.release()));
    }
    spec
}

fn make_user_only_folder(folder: &Path) {
    make_folder(folder);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
    }
}

/// Why agents that need HikariSub's private tools channel can't have one here; empty when they
/// can. Claude Code doesn't need one.
pub fn channel_problem(bridge: &Path, launcher: &dyn SandboxLauncher) -> String {
    match low_rights_helper_beside(bridge) {
        Some(helper) if !helper.is_file() => format!(
            "HikariSub's low-rights helper is missing ({})",
            native(&helper)
        ),
        Some(_) => launcher
            .open_pipe(&SandboxProfile {
                low_rights_helper: low_rights_helper_beside(bridge),
                ..SandboxProfile::default()
            })
            .map_or_else(|e| e.to_string(), |_| String::new()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::KeyError;
    use std::sync::Mutex;

    struct NoKeys;

    impl KeyStore for NoKeys {
        fn read(&mut self, _: &str) -> Result<String, KeyError> {
            Err(KeyError::NotFound)
        }
        fn write(&mut self, _: &str, _: &str) -> Result<(), KeyError> {
            Ok(())
        }
        fn remove(&mut self, _: &str) -> Result<(), KeyError> {
            Ok(())
        }
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("hikari-specs-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(installed(&path))
        }

        fn program(&self, path: &str, content: &str) -> PathBuf {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            }
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn claude_writes_only_its_own_state_and_the_sidecar_sets_only_its_markers() {
        let dir = TempDir::new("claude");
        let program = dir.program("versions/2.1.317", "ELF");
        let work = dir.0.join("work");
        let spec = claude_agent(&program, "/h", &work);
        assert_eq!(spec.program, program);
        let sandbox = spec.sandbox.unwrap();
        let opened = if cfg!(windows) {
            program.clone()
        } else {
            dir.0.join("versions")
        };
        assert_eq!(sandbox.read_execute, [opened]);
        assert_eq!(
            sandbox.read_write,
            [
                PathBuf::from("/h/.claude"),
                PathBuf::from("/h/.claude.json"),
                work.clone()
            ]
        );
        assert!(work.join("tmp").is_dir());
        assert_eq!(spec.environment["TMPDIR"], native(&work.join("tmp")));
        assert!(spec.allowed_env.contains("CLAUDE_CODE_ENTRYPOINT"));
        assert!(!spec.allowed_env.contains("ANTHROPIC_BASE_URL"));
    }

    #[test]
    fn codex_runs_the_native_binary_behind_npms_launcher_with_hikaris_own_home() {
        let dir = TempDir::new("codex");
        let launcher = dir.program(
            "node_modules/@openai/codex/bin/codex.js",
            "#!/usr/bin/env node\n",
        );
        let name = if cfg!(windows) { "codex.exe" } else { "codex" };
        let native_codex = dir.program(
            &format!("node_modules/@openai/codex-x64/vendor/target/bin/{name}"),
            "ELF",
        );
        let home = dir.0.join("home");
        let lease = Arc::new(CodexLease::new(
            Arc::new(Mutex::new(NoKeys)),
            &home,
            Arc::new(|_| true),
        ));
        let bridge = Path::new("/app/hikarisub");
        let codex = |program: &Path| {
            codex_agent(
                program,
                &home,
                dir.0.join("work"),
                Arc::clone(&lease),
                bridge,
            )
        };
        let spec = codex(&launcher).unwrap();
        assert_eq!(spec.program, native_codex);
        assert_eq!(spec.environment["CODEX_HOME"], native(&home));
        assert!(home.is_dir());
        assert!(spec.guard.is_some());
        let validate = spec.validate_arguments.unwrap();
        assert!(validate(&["--dangerously-bypass-approvals-and-sandbox".to_owned()]).is_err());
        assert!(spec.before.unwrap()().is_err(), "nobody is signed in");

        assert_eq!(codex(&native_codex).unwrap().program, native_codex);
        fs::remove_file(&native_codex).unwrap();
        assert!(codex(&launcher).is_none());
    }

    #[test]
    fn codex_is_pointed_at_the_channel_without_the_token() {
        let bridge = Path::new("/app/hikarisub");
        let common = [
            "-c",
            r#"mcp_servers.hikari.default_tools_approval_mode="approve""#,
            "-c",
            "mcp_servers.hikari.tool_timeout_sec=86400",
        ];
        assert_eq!(
            codex_channel_arguments(
                &ChannelAddress::Url("http://127.0.0.1:9/mcp".into()),
                bridge
            ),
            [
                &[
                    "-c",
                    r#"mcp_servers.hikari.url="http://127.0.0.1:9/mcp""#,
                    "-c",
                    r#"mcp_servers.hikari.bearer_token_env_var="HIKARI_MCP_TOKEN""#,
                ][..],
                &common
            ]
            .concat()
        );
        let command = format!(
            "mcp_servers.hikari.command={}",
            toml_string(&native(bridge))
        );
        assert_eq!(
            codex_channel_arguments(
                &ChannelAddress::Pipe(r"\\.\pipe\hikarisub-ch-1".into()),
                bridge
            ),
            [
                &[
                    "-c",
                    command.as_str(),
                    "-c",
                    r#"mcp_servers.hikari.args=["--mcp","--channel","\\\\.\\pipe\\hikarisub-ch-1"]"#,
                    "-c",
                    r#"mcp_servers.hikari.env_vars=["HIKARI_MCP_TOKEN"]"#,
                ][..],
                &common
            ]
            .concat()
        );
    }

    #[test]
    fn an_acp_agent_writes_only_its_own_folders_and_takes_no_arguments() {
        let dir = TempDir::new("acp");
        let program = dir.program("bin/opencode", "ELF");
        let bridge = dir.0.join("app/bin/hikarisub");
        let work = dir.0.join("work");
        let spec = open_code_agent(&program, dir.0.join("home"), &work, &bridge);
        assert_eq!(spec.arguments, ["acp"]);
        let sandbox = spec.sandbox.unwrap();
        assert_eq!(sandbox.name, "HikariSub.AI.OpenCode");
        assert_eq!(
            sandbox.read_execute,
            [
                dir.0.join("bin"),
                dir.0.join("app/lib"),
                dir.0.join("app/bin")
            ]
        );
        assert!(sandbox.read.is_empty());
        assert_eq!(sandbox.read_write.len(), 5);
        assert_eq!(sandbox.read_write[4], work);
        assert!(sandbox.read_write[..4].iter().all(|folder| {
            folder.is_dir()
                && folder.starts_with(dir.0.join("home"))
                && folder.ends_with("opencode")
        }));
        let validate = spec.validate_arguments.unwrap();
        assert!(validate(&["--dangerously-skip-permissions".to_owned()]).is_err());

        let folder = dir.0.join("custom");
        let custom = custom_acp_agent(&program, vec!["--stdio".to_owned()], &folder, &bridge);
        assert_eq!(custom.environment["HOME"], native(&folder.join("home")));
        assert_eq!(
            custom.sandbox.unwrap().read_write,
            [folder.clone(), folder.join("work")]
        );
    }
}

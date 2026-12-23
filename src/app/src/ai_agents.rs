use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};
use std::thread;
use std::time::Duration;

use gpui::{App, Entity};
use hikari_ai::HttpFetcher;
use hikari_ai::broker::{
    ANTIGRAVITY_TOKEN_FILE, LentRoots, antigravity_agent, channel_problem, claude_agent,
    codex_agent, custom_acp_agent, lend_roots, open_code_agent, system_roots,
};
use hikari_ai::cli::{
    AgentHost, AgentLatestSources, AgentLatestVersions, claude_update_channel,
    detect_agent_install, find_agent_cli, probe_agent_cli,
};
use hikari_ai::features::{
    ANTIGRAVITY_AGENT_ID, AiFeaturePorts, AiFeatures, DynKeyStore, OPENCODE_AGENT_ID,
    PrivateTokenFile, is_inside,
};
use hikari_ai::sandbox::low_rights_helper_beside;
use hikari_ai::signin::{CodexLease, codex_auth_path};
use hikari_os_hooks::{OsSandbox, is_for_user_alone, keep_for_user_alone};
use hikari_shell::{ProjectChanged, ProjectsEntity, ProjectsHandle};

/// Where the Codex that HikariSub runs keeps its sign-in and settings, apart from the user's own.
pub(crate) fn codex_home(user_folder: &Path) -> PathBuf {
    user_folder.join("ai/agents/codex/home")
}

/// Lends the Codex sign-in into its folder, after taking back what a crash left there.
pub(crate) struct CodexSignIn {
    home: PathBuf,
    leftover: Once,
}

impl CodexSignIn {
    fn lease(&self, keys: &Arc<Mutex<DynKeyStore>>) -> CodexLease<DynKeyStore> {
        let lease = CodexLease::new(Arc::clone(keys), &self.home, Arc::new(is_private));
        self.leftover.call_once(|| lease.take_back_leftover());
        lease
    }
}

fn is_private(folder: &Path) -> bool {
    is_for_user_alone(folder) || keep_for_user_alone(folder)
}

/// The folders open as Projects. A program inside one is never an agent.
#[derive(Clone, Default)]
pub(crate) struct ProjectFolders(Arc<Mutex<Vec<PathBuf>>>);

impl ProjectFolders {
    fn all(&self) -> Vec<PathBuf> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn read_from(&self, projects: &Entity<ProjectsEntity>, cx: &App) {
        let open = projects.read(cx).roots().map(Path::to_path_buf).collect();
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = open;
    }

    fn agent_program(&self, command: &str) -> Option<PathBuf> {
        let (program, _) = find_agent_cli(command, &[]);
        (!program.is_empty() && !is_inside(&program, &self.all())).then(|| program.into())
    }

    /// Keeps the agents in step with the open Projects. Call it before anything can start an agent.
    pub(crate) fn follow(&self, features: &AiFeatures, cx: &mut App) {
        let projects = cx.global::<ProjectsHandle>().0.clone();
        self.read_from(&projects, cx);
        let refused = self.clone();
        features.set_project_roots(Arc::new(move || refused.all()));
        let (folders, features) = (self.clone(), features.clone());
        cx.subscribe(&projects, move |projects, _: &ProjectChanged, cx| {
            folders.read_from(&projects, cx);
            features.projects_changed();
        })
        .detach();
    }
}

/// Lends sign-ins only while the app runs: takes back what a crash left, and ends the agents on quit.
pub(crate) fn lend_while_running(features: &AiFeatures, codex: Option<Arc<CodexSignIn>>, cx: &App) {
    if let Some(codex) = codex.filter(|codex| codex_auth_path(&codex.home).exists()) {
        let keys = features.key_store();
        thread::spawn(move || codex.lease(&keys));
    }
    let features = features.clone();
    cx.on_app_quit(move |_| {
        features.close();
        async {}
    })
    .detach();
}

struct WebFetcher(ureq::Agent);

impl HttpFetcher for WebFetcher {
    fn get(&self, url: &str, max_bytes: usize, timeout_ms: u64) -> Result<Vec<u8>, String> {
        let request = ureq::http::Request::get(url)
            .header("User-Agent", "HikariSub")
            .body(())
            .map_err(|error| error.to_string())?;
        let request = self
            .0
            .configure_request(request)
            .timeout_global(Some(Duration::from_millis(timeout_ms)))
            .build();
        let mut answer =
            hikari_net_sys::send(&self.0, request).map_err(|error| error.to_string())?;
        answer
            .body_mut()
            .with_config()
            .limit(max_bytes as u64)
            .read_to_vec()
            .map_err(|error| error.to_string())
    }
}

/// Splits as Qt's `QProcess::splitCommand`: at spaces, except inside double quotes, and three quotes
/// in a row stand for one.
fn split_arguments(line: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    let mut argument = String::new();
    let (mut quotes, mut quoted) = (0, false);
    for c in line.chars() {
        if c == '"' {
            quotes += 1;
            if quotes == 3 {
                quotes = 0;
                argument.push(c);
            }
            continue;
        }
        if quotes == 1 {
            quoted = !quoted;
        }
        quotes = 0;
        if quoted || !c.is_whitespace() {
            argument.push(c);
        } else if !argument.is_empty() {
            arguments.push(std::mem::take(&mut argument));
        }
    }
    if !argument.is_empty() {
        arguments.push(argument);
    }
    arguments
}

fn this_machine(home: &Path) -> AgentHost {
    let volta = env::var("VOLTA_HOME")
        .ok()
        .filter(|folder| !folder.is_empty());
    AgentHost {
        home: home.to_string_lossy().into_owned(),
        volta_home: volta.unwrap_or_else(|| home.join(".volta").to_string_lossy().into_owned()),
        windows: cfg!(windows),
        find_tool: Some(Box::new(|tool, folders| {
            let folders: Vec<&str> = folders.iter().map(String::as_str).collect();
            let (beside, _) = find_agent_cli(tool, &folders);
            if !beside.is_empty() && !folders.is_empty() {
                return beside;
            }
            find_agent_cli(tool, &[]).0
        })),
    }
}

/// Finds the installed agents and says how each one runs, always through the sandbox launcher.
pub(crate) fn agent_ports(
    user_folder: Option<&Path>,
    projects: &ProjectFolders,
    ports: &mut AiFeaturePorts,
) -> Option<Arc<CodexSignIn>> {
    let (Some(user_folder), Some(home), Ok(bridge)) =
        (user_folder, env::home_dir(), env::current_exe())
    else {
        return None;
    };
    let ai = user_folder.join("ai");
    let agents = ai.join("agents");
    let codex_sign_in = Arc::new(CodexSignIn {
        home: codex_home(user_folder),
        leftover: Once::new(),
    });

    ports.agents = Some(Arc::new({
        let (projects, agents, home, bridge) = (
            projects.clone(),
            agents.clone(),
            home.clone(),
            bridge.clone(),
        );
        let codex_sign_in = Arc::clone(&codex_sign_in);
        let roots = Arc::new(LentRoots::new(&agents.join("codex/roots"), system_roots));
        move |broker, keys| {
            if let Some(claude) = projects.agent_program("claude") {
                broker.register("claude", claude_agent(claude, &home, agents.join("claude")));
            }
            if let Some(codex) = projects.agent_program("codex") {
                let lease = Arc::new(codex_sign_in.lease(keys));
                let work = agents.join("codex/work");
                let spec = codex_agent(codex, &codex_sign_in.home, work, lease, &bridge);
                if let Some(mut spec) = spec {
                    // Codex can't read the certificate stores with the low rights it runs with.
                    if cfg!(windows) && !system_roots().is_empty() {
                        lend_roots(&mut spec, Arc::clone(&roots));
                    }
                    broker.register("codex", spec);
                }
            }
        }
    }));
    ports.agent_on_path = Some(Arc::new({
        let projects = projects.clone();
        move |agent| projects.agent_program(agent).is_some()
    }));
    ports.acp_cli = Some(Arc::new(|command| {
        let program = if Path::new(command).is_absolute() {
            command.to_owned()
        } else {
            find_agent_cli(command, &[]).0
        };
        Some(PathBuf::from(program)).filter(|program| program.is_file())
    }));
    ports.antigravity_token = Some(PrivateTokenFile {
        path: agents.join("antigravity").join(ANTIGRAVITY_TOKEN_FILE),
        can_privatize: Arc::new(is_private),
    });
    ports.acp_spec = Some(Arc::new({
        let (agents, home, bridge) = (agents.clone(), home.clone(), bridge.clone());
        move |agent, antigravity| {
            Some(match agent.id.as_str() {
                OPENCODE_AGENT_ID => {
                    open_code_agent(&agent.program, &home, agents.join("opencode"), &bridge)
                }
                ANTIGRAVITY_AGENT_ID => antigravity_agent(
                    &agent.program,
                    agents.join("antigravity"),
                    &bridge,
                    antigravity,
                ),
                id => custom_acp_agent(
                    &agent.program,
                    split_arguments(&agent.arguments),
                    agents.join("custom").join(id),
                    &bridge,
                ),
            })
        }
    }));
    let low_rights = low_rights_helper_beside(&bridge).is_some();
    ports.tools_channel_problem = Some(Arc::new(move || channel_problem(&bridge, &OsSandbox)));
    ports.find_agent = Some(Arc::new({
        let projects = projects.clone();
        move |agent| probe_agent_cli(agent, &[], |program| is_inside(program, &projects.all()))
    }));
    ports.agent_install = Some(Arc::new({
        let host = this_machine(&home);
        move |cli| detect_agent_install(&cli.agent, &cli.path, &cli.real_path, &host)
    }));
    ports.low_rights = low_rights;
    ports.codex_auth_path = Some(home.join(".codex/auth.json"));
    let versions = AgentLatestVersions::new(
        ai.join("agent-versions.json"),
        AgentLatestSources::default(),
        WebFetcher(ureq::Agent::new_with_config(hikari_net_sys::client_config(
            |config| config,
        ))),
    );
    ports.agent_latest = Some(Arc::new(move |install| {
        let version = versions.latest(install, &claude_update_channel(&home));
        (!version.is_empty()).then_some(version)
    }));
    ports.use_catalog = true;
    Some(codex_sign_in)
}

#[cfg(test)]
mod tests {
    use std::{env, fs, process};

    use gpui::{AppContext as _, TestAppContext};
    use hikari_ai::features::AiSettingsStore;
    use hikari_settings::{MemoryStorage, WindowId, ids};
    use hikari_shell::OpenProject;

    use super::*;

    #[gpui::test]
    fn an_agent_inside_an_open_project_is_never_offered(cx: &mut TestAppContext) {
        let root = env::temp_dir().join(format!("hikari-agent-project-{}", process::id()));
        let project = root.join("episode");
        fs::create_dir_all(&project).unwrap();
        for program in [root.join("agy"), project.join("opencode")] {
            fs::write(program, "").unwrap();
        }
        let mut settings = AiSettingsStore::new(MemoryStorage::default());
        settings.set(ids::AI_OFF, false).unwrap();
        let (outside, inside) = (root.clone(), project.clone());
        let ports = AiFeaturePorts {
            acp_cli: Some(Arc::new(move |command| {
                [&outside, &inside]
                    .map(|folder| folder.join(command))
                    .into_iter()
                    .find(|program| program.is_file())
            })),
            ..AiFeaturePorts::default()
        };
        let features = AiFeatures::new(Arc::new(Mutex::new(settings)), ports);
        let projects = cx.new(|_| ProjectsEntity::new());
        let open = |root: Option<&Path>, cx: &mut TestAppContext| {
            projects.update(cx, |projects, cx| {
                let project = root.map(|root| OpenProject {
                    root: root.to_path_buf(),
                    name: String::new(),
                    trusted: true,
                });
                projects.set_project(WindowId(1), project, cx);
            });
        };
        open(Some(&project), cx);
        cx.update(|cx| {
            cx.set_global(ProjectsHandle(projects.clone()));
            ProjectFolders::default().follow(&features, cx);
        });
        let offered = || features.offered_agents();

        assert_eq!(offered(), ["acp:antigravity"], "open before the AI started");
        open(None, cx);
        assert_eq!(offered(), ["acp:opencode", "acp:antigravity"]);
        open(Some(&root), cx);
        assert!(offered().is_empty(), "opened while the AI runs");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn custom_agent_arguments_split_as_in_qt() {
        for (line, arguments) in [
            ("acp --model  fast", vec!["acp", "--model", "fast"]),
            (r#"--name "My agent" -v"#, vec!["--name", "My agent", "-v"]),
            (r#"--say """hi""""#, vec!["--say", r#""hi""#]),
            ("", vec![]),
        ] {
            assert_eq!(split_arguments(line), arguments, "{line}");
        }
    }
}

use super::{AiSettingsController, spawn_background};
use crate::broker::ANTIGRAVITY_MINIMUM_VERSION;
use crate::cli::{
    AgentBadge, AgentCli, AgentCompat, AgentInstall, AgentInstallMethod, AgentUpdateOutcome,
    agent_badge,
};
use crate::features::{AcpAgent, update_agent_cli};
use crate::mcp_server::new_mcp_token;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{env, thread};

const ANTIGRAVITY: &str = "agy";
const ACP_CLIS: [&str; 2] = ["opencode", ANTIGRAVITY];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentRow {
    pub id: String,
    pub found: bool,
    /// The version manager's shim that led nowhere.
    pub missing: String,
    /// `sandbox` or `channel` when this system can't run it safely.
    pub refused: &'static str,
    pub low_rights: bool,
    /// Whether it speaks ACP, so HikariSub never updates it.
    pub acp: bool,
    pub path: String,
    pub version: String,
    pub latest: String,
    pub badge: String,
    pub method: String,
    pub minimum: String,
    pub can_update: bool,
    pub command: String,
    pub session: bool,
    pub updating: bool,
    pub outcome: String,
    pub last_line: String,
}

impl AgentRow {
    pub fn update_failed(&self) -> bool {
        matches!(self.outcome.as_str(), "unchanged" | "failed" | "timedOut")
    }

    pub fn needs_update(&self) -> bool {
        matches!(self.badge.as_str(), "update" | "unsupported" | "broken")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomAgentRow {
    pub agent: AcpAgent,
    /// Whether its program has been looked for.
    pub checked: bool,
    pub path: String,
    /// `sandbox`, `channel` or `project`.
    pub refused: &'static str,
    pub low_rights: bool,
}

#[derive(Default)]
pub(super) struct AgentEntry {
    cli: Option<AgentCli>,
    missing: String,
    install: AgentInstall,
    latest: String,
    session: bool,
    updating: bool,
    cancel: Option<Arc<AtomicBool>>,
    outcome: String,
    last_line: String,
}

pub(super) struct CustomProgram {
    path: String,
    refused: &'static str,
}

pub(super) fn new_agent_entries() -> BTreeMap<String, AgentEntry> {
    ["claude", "codex"]
        .into_iter()
        .chain(ACP_CLIS)
        .map(|name| (name.to_owned(), AgentEntry::default()))
        .collect()
}

fn method_id(method: AgentInstallMethod) -> &'static str {
    match method {
        AgentInstallMethod::Native => "native",
        AgentInstallMethod::Npm => "npm",
        AgentInstallMethod::Pnpm => "pnpm",
        AgentInstallMethod::Bun => "bun",
        AgentInstallMethod::Yarn => "yarn",
        AgentInstallMethod::Volta => "volta",
        AgentInstallMethod::Homebrew => "homebrew",
        AgentInstallMethod::WinGet => "winget",
        AgentInstallMethod::Chocolatey => "chocolatey",
        AgentInstallMethod::Mise => "mise",
        AgentInstallMethod::Unknown => "",
    }
}

fn badge_id(badge: AgentBadge) -> &'static str {
    match badge {
        AgentBadge::Current => "current",
        AgentBadge::UpdateAvailable => "update",
        AgentBadge::Unsupported => "unsupported",
        AgentBadge::KnownBroken => "broken",
        AgentBadge::Unknown => "",
    }
}

fn outcome_id(outcome: AgentUpdateOutcome) -> &'static str {
    match outcome {
        AgentUpdateOutcome::Updated => "updated",
        AgentUpdateOutcome::Unchanged => "unchanged",
        AgentUpdateOutcome::TimedOut => "timedOut",
        AgentUpdateOutcome::Cancelled => "cancelled",
        AgentUpdateOutcome::Failed => "failed",
    }
}

fn shown_path(path: &str) -> String {
    let home = env::home_dir().filter(|_| cfg!(unix));
    let below_home =
        home.and_then(|home| Path::new(path).strip_prefix(home).ok().map(PathBuf::from));
    below_home.map_or_else(|| path.to_owned(), |rest| format!("~/{}", rest.display()))
}

fn acp_install(name: &str) -> AgentInstall {
    AgentInstall {
        manual_command: if name == ANTIGRAVITY {
            "agy update".to_owned()
        } else {
            String::new()
        },
        ..AgentInstall::default()
    }
}

impl AiSettingsController {
    pub fn agents(&self) -> Vec<AgentRow> {
        let compat = self
            .features
            .updater()
            .and_then(|updater| updater.try_lock().ok().map(|u| u.agent_compat().clone()));
        let mut st = self.inner.lock().expect("settings ctrl");
        if let Some(compat) = compat {
            st.agent_compat = compat;
        }
        let compat_of = |name: &str| {
            let known = st.agent_compat.get(name);
            let mut compat = known.map_or_else(AgentCompat::default, |known| AgentCompat {
                minimum: known.minimum.clone(),
                broken: known.broken.clone(),
            });
            if name == ANTIGRAVITY {
                compat.minimum = ANTIGRAVITY_MINIMUM_VERSION.to_owned();
            }
            compat
        };
        st.agents
            .iter()
            .map(|(name, entry)| self.agent_row(name, entry, &compat_of(name)))
            .collect()
    }

    fn agent_row(&self, name: &str, entry: &AgentEntry, compat: &AgentCompat) -> AgentRow {
        let Some(cli) = &entry.cli else {
            return AgentRow {
                id: name.to_owned(),
                missing: entry.missing.clone(),
                ..AgentRow::default()
            };
        };
        AgentRow {
            id: name.to_owned(),
            found: true,
            missing: String::new(),
            refused: self.features.agent_refusal_kind(name),
            low_rights: self.features.runs_with_low_rights(name),
            acp: ACP_CLIS.contains(&name),
            path: shown_path(&cli.path),
            version: cli.version.clone(),
            latest: entry.latest.clone(),
            badge: badge_id(agent_badge(&cli.version, &entry.latest, compat)).to_owned(),
            method: method_id(entry.install.method).to_owned(),
            minimum: compat.minimum.clone(),
            can_update: !entry.install.program.is_empty(),
            command: entry.install.manual_command.clone(),
            session: entry.session,
            updating: entry.updating,
            outcome: entry.outcome.clone(),
            last_line: entry.last_line.clone(),
        }
    }

    /// Looks for every agent, its sign-in and its newest version. May ask for the keychain.
    pub fn check_agents(&self) {
        self.features.refresh_agents();
        self.refresh_agent_sessions();
        thread::scope(|scope| {
            scope.spawn(|| {
                self.check_codex();
                self.check_antigravity();
            });
            scope.spawn(|| self.check_custom_agents());
            for name in new_agent_entries().into_keys() {
                scope.spawn(move || self.check_agent(&name));
            }
        });
    }

    pub fn check_agents_in_background(&self) {
        let ctrl = self.clone();
        spawn_background(move || ctrl.check_agents());
    }

    fn change_agent<T>(&self, name: &str, change: impl FnOnce(&mut AgentEntry) -> T) -> Option<T> {
        let changed = {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.agents.get_mut(name).map(change)
        };
        self.emit();
        changed
    }

    fn check_agent(&self, name: &str) {
        let ports = self.features.ports();
        let Some(find) = &ports.find_agent else {
            return;
        };
        let (cli, missing) = find(name);
        let install = if ACP_CLIS.contains(&name) {
            acp_install(name)
        } else {
            let install_of = ports.agent_install.as_ref();
            let install = cli.as_ref().zip(install_of).map(|(cli, of)| of(cli));
            install.unwrap_or_default()
        };
        if name == "codex" {
            let mut st = self.inner.lock().expect("settings ctrl");
            st.codex.found = cli.is_some();
            st.codex.path = cli.as_ref().map(|c| c.path.clone()).unwrap_or_default();
            st.codex.version = cli.as_ref().map(|c| c.version.clone()).unwrap_or_default();
        }
        let has_newest = cli.is_some() && !ACP_CLIS.contains(&name);
        let checked = self.change_agent(name, |entry| {
            if !entry.updating {
                entry.cli = cli;
                entry.missing = missing;
                entry.install = install.clone();
            }
            !entry.updating
        });
        if checked == Some(true)
            && has_newest
            && let Some(latest_of) = &ports.agent_latest
        {
            let latest = latest_of(&install).unwrap_or_default();
            self.change_agent(name, |entry| entry.latest = latest);
        }
    }

    pub fn update_agent_in_background(&self, agent: &str) {
        let (ctrl, agent) = (self.clone(), agent.to_owned());
        spawn_background(move || ctrl.update_agent(&agent));
    }

    pub fn update_agent(&self, agent: &str) {
        self.refresh_agent_sessions();
        let started = self.change_agent(agent, |entry| {
            let cli = entry.cli.clone()?;
            if entry.install.program.is_empty() || entry.session || entry.updating {
                return None;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            entry.updating = true;
            entry.cancel = Some(Arc::clone(&cancel));
            entry.outcome.clear();
            entry.last_line.clear();
            Some((entry.install.clone(), cli, cancel))
        });
        let Some((install, cli, cancel)) = started.flatten() else {
            return;
        };
        let path = PathBuf::from(&cli.path);
        let (outcome, version, last_line) = match &self.features.ports().agent_update {
            Some(update) => update(&install, &path, &cli.version),
            None => update_agent_cli(&install, &path, &cli.version, &cancel),
        };
        self.change_agent(agent, |entry| {
            entry.updating = false;
            entry.cancel = None;
            entry.outcome = outcome_id(outcome).to_owned();
            entry.last_line = last_line;
            if outcome == AgentUpdateOutcome::Updated
                && let Some(cli) = &mut entry.cli
            {
                cli.version = version;
            }
        });
    }

    pub fn cancel_agent_update(&self, agent: &str) {
        let st = self.inner.lock().expect("settings ctrl");
        if let Some(cancel) = st.agents.get(agent).and_then(|a| a.cancel.as_ref()) {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    pub fn refresh_agent_sessions(&self) {
        let mut changed = false;
        {
            let mut st = self.inner.lock().expect("settings ctrl");
            for (name, entry) in &mut st.agents {
                let session = self.features.agent_sessions(name) > 0;
                changed |= entry.session != session;
                entry.session = session;
            }
        }
        if changed {
            self.emit();
        }
    }

    pub fn custom_agents(&self) -> Vec<CustomAgentRow> {
        let agents = self.features.parse_custom_agent_specs();
        let st = self.inner.lock().expect("settings ctrl");
        let row = |agent: AcpAgent| {
            let program = st.custom_programs.get(&agent.command);
            CustomAgentRow {
                checked: program.is_some(),
                path: program.map(|p| p.path.clone()).unwrap_or_default(),
                refused: program.map_or("", |p| p.refused),
                low_rights: self.features.runs_with_low_rights("acp:custom"),
                agent,
            }
        };
        agents.into_iter().map(row).collect()
    }

    /// Looks for the programs of the user's own agents.
    pub fn check_custom_agents(&self) {
        let ports = self.features.ports();
        let program_of = |command: &str| {
            let path = ports.acp_cli.as_ref().and_then(|find| find(command));
            let path = path.map(|path| path.to_string_lossy().into_owned());
            let path = path.unwrap_or_default();
            let refused = if path.is_empty() {
                ""
            } else {
                self.features.program_refusal_kind(&path)
            };
            CustomProgram { path, refused }
        };
        let agents = self.features.parse_custom_agent_specs();
        let programs = agents
            .into_iter()
            .map(|agent| (program_of(&agent.command), agent.command))
            .map(|(program, command)| (command, program))
            .collect();
        self.inner.lock().expect("settings ctrl").custom_programs = programs;
        self.emit();
    }

    fn check_custom_agents_in_background(&self) {
        let ctrl = self.clone();
        spawn_background(move || ctrl.check_custom_agents());
    }

    /// Saves the user's own agent, as a new one when it has no id.
    pub fn save_custom_agent(&self, mut agent: AcpAgent) {
        if agent.id.is_empty() {
            agent.id = format!("custom-{}", &new_mcp_token()[..16]);
        }
        self.features.save_custom_agent(&agent);
        self.check_custom_agents_in_background();
    }

    pub fn remove_custom_agent(&self, id: &str) {
        self.features.remove_custom_agent(id);
        self.emit();
    }
}

use std::io::{stdin, stdout};
use std::process::ExitCode;

use hikari_ai::mcp_bridge::{MCP_TOKEN_VARIABLE, relay_http, relay_local};
use hikari_ai::mcp_server::{McpEndpoint, mcp_endpoint_file, read_mcp_endpoint};
use hikari_settings::{UserFolder, UserFolderEnv};

/// `--mcp` and the private channel of the agent session that started it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct McpSwitch {
    pub(crate) on: bool,
    channel: Option<String>,
    channel_url: Option<String>,
}

impl McpSwitch {
    /// Takes `argument`, and answers whether it used the `value` after it.
    pub(crate) fn take(&mut self, argument: &str, value: Option<&String>) -> bool {
        let slot = match argument {
            "--channel" => &mut self.channel,
            "--channel-url" => &mut self.channel_url,
            _ => {
                self.on = true;
                return false;
            }
        };
        *slot = value.filter(|value| !value.is_empty()).cloned();
        value.is_some()
    }

    pub(crate) fn run(self) -> ExitCode {
        let token = std::env::var(MCP_TOKEN_VARIABLE).unwrap_or_default();
        let relayed = match self {
            Self {
                channel_url: Some(url),
                ..
            } => relay_http(&url, &token, stdin(), stdout()),
            Self {
                channel: Some(name),
                ..
            } => relay_channel(name, token),
            _ => relay_local(&running_app(), stdin(), stdout()),
        };
        match relayed {
            Ok(()) => ExitCode::SUCCESS,
            Err(problem) => {
                eprintln!("{problem}");
                ExitCode::FAILURE
            }
        }
    }
}

#[cfg(windows)]
fn relay_channel(name: String, token: String) -> Result<(), String> {
    let app = hikari_os_hooks::connect_agent_pipe(&name)
        .map_err(|_| hikari_ai::mcp_server::NOT_LISTENING_MESSAGE)?;
    hikari_ai::mcp_bridge::relay_pipe(Box::new(app), &token, stdin(), stdout())
}

#[cfg(not(windows))]
fn relay_channel(name: String, token: String) -> Result<(), String> {
    let channel = McpEndpoint {
        socket: name,
        token,
        port: 0,
    };
    relay_local(&channel, stdin(), stdout())
}

fn running_app() -> McpEndpoint {
    let folder = UserFolder::locate(&UserFolderEnv::current(false, None));
    read_mcp_endpoint(&mcp_endpoint_file(folder.root())).unwrap_or_default()
}

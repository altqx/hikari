use std::io::{stdin, stdout};
use std::process::ExitCode;

use hikari_ai::mcp_bridge::{
    MCP_TOKEN_VARIABLE, McpBridgeConfig, relay_http_with_config, relay_local_with_config,
};
use hikari_ai::mcp_server::{McpEndpoint, mcp_endpoint_file, read_mcp_endpoint};
use hikari_settings::UserFolder;

/// `--mcp` and the private channel of the agent session that started it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct McpSwitch {
    pub(crate) on: bool,
    channel: Option<String>,
    channel_url: Option<String>,
    profile: Option<String>,
    groups: Option<String>,
}

impl McpSwitch {
    /// Takes `argument`, and answers whether it used the `value` after it.
    pub(crate) fn take(&mut self, argument: &str, value: Option<&String>) -> bool {
        let slot = match argument {
            "--channel" => &mut self.channel,
            "--channel-url" => &mut self.channel_url,
            "--mcp-profile" => &mut self.profile,
            "--mcp-groups" => &mut self.groups,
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
        let config = McpBridgeConfig::from_env_and_overrides(self.profile, self.groups);
        let relayed = match (self.channel_url, self.channel) {
            (Some(url), _) => relay_http_with_config(&url, &token, &config, stdin(), stdout()),
            (None, Some(name)) => relay_channel(name, token, &config),
            (None, None) => relay_local_with_config(&running_app(), &config, stdin(), stdout()),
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
fn relay_channel(name: String, token: String, config: &McpBridgeConfig) -> Result<(), String> {
    let app = hikari_os_hooks::connect_agent_pipe(&name)
        .map_err(|_| hikari_ai::mcp_server::NOT_LISTENING_MESSAGE)?;
    hikari_ai::mcp_bridge::relay_pipe_with_config(Box::new(app), &token, config, stdin(), stdout())
}

#[cfg(not(windows))]
fn relay_channel(name: String, token: String, config: &McpBridgeConfig) -> Result<(), String> {
    let channel = McpEndpoint {
        socket: name,
        token,
        port: 0,
    };
    relay_local_with_config(&channel, config, stdin(), stdout())
}

fn running_app() -> McpEndpoint {
    let folder = UserFolder::current();
    read_mcp_endpoint(&mcp_endpoint_file(folder.root())).unwrap_or_default()
}

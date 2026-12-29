use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;

use hikari_ai::mcp_bridge::{CHANNEL_CLOSED_MESSAGE, LOOPBACK_ONLY_MESSAGE, MCP_TOKEN_VARIABLE};
use hikari_ai::mcp_server::{
    McpEndpoint, McpServer, NOT_LISTENING_MESSAGE, mcp_endpoint_file, write_mcp_endpoint,
};
use serde_json::Value;

const TOKEN: &str = "session-token";
const TWO_REQUESTS: &str = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n\n\
                            {\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}";

fn user_folder(label: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("hikari-mcp-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("create the user folder");
    folder
}

fn run_bridge(arguments: &[&str], user_folder: &Path, token: &str) -> Output {
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_hikarisub"))
        .arg("--mcp")
        .args(arguments)
        .env("HIKARISUB_USER_DIR", user_folder)
        .env(MCP_TOKEN_VARIABLE, token)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start hikarisub --mcp");
    let mut stdin = bridge.stdin.take().expect("the bridge's stdin");
    let _ = stdin.write_all(TWO_REQUESTS.as_bytes());
    drop(stdin);
    bridge.wait_with_output().expect("the bridge ends")
}

fn answered_ids(output: &Output) -> Vec<i64> {
    let mut ids: Vec<i64> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("one JSON answer per line"))
        .map(|answer| answer["id"].as_i64().expect("an answer names its request"))
        .collect();
    ids.sort_unstable();
    ids
}

#[test]
fn an_agent_gets_every_answer_over_each_channel_before_the_bridge_ends() {
    let folder = user_folder("answers");
    let server = McpServer::new(Arc::new(|| None), TOKEN);
    let socket = server.listen_local().expect("listen on the local socket");
    let port = server.listen_http(0).expect("listen over HTTP");
    let url = format!("http://127.0.0.1:{port}/mcp");
    let endpoint = McpEndpoint {
        socket: socket.clone(),
        token: TOKEN.to_owned(),
        port,
    };
    assert!(write_mcp_endpoint(&mcp_endpoint_file(&folder), &endpoint));

    let ways: &[(&[&str], &str)] = &[
        (&[], ""),
        #[cfg(not(windows))]
        (&["--channel", &socket], TOKEN),
        (&["--channel-url", &url], TOKEN),
    ];
    for &(arguments, token) in ways {
        let output = run_bridge(arguments, &folder, token);
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        assert_eq!(answered_ids(&output), [1, 2], "{arguments:?}");
    }
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_bridge_without_a_channel_says_why_and_fails() {
    let folder = user_folder("refusals");
    let server = McpServer::new(Arc::new(|| None), TOKEN);
    let port = server.listen_http(0).expect("listen over HTTP");
    let url = format!("http://127.0.0.1:{port}/mcp");

    let refusals: [(&[&str], &str); 3] = [
        (&[], NOT_LISTENING_MESSAGE),
        (&["--channel-url", &url], CHANNEL_CLOSED_MESSAGE),
        (
            &["--channel-url", "http://192.0.2.1/mcp"],
            LOOPBACK_ONLY_MESSAGE,
        ),
    ];
    for (arguments, problem) in refusals {
        let output = run_bridge(arguments, &folder, "wrong-token");
        assert_eq!(output.status.code(), Some(1), "{arguments:?}");
        assert_eq!(String::from_utf8_lossy(&output.stderr).trim(), problem);
        assert!(output.stdout.is_empty(), "{arguments:?}");
    }
    let _ = fs::remove_dir_all(&folder);
}

#[cfg(windows)]
#[test]
fn an_agent_reaches_its_private_pipe_only_with_the_token() {
    use hikari_ai::mcp_bridge::{McpBridgeConfig, relay_pipe_with_config};
    use hikari_os_hooks::{AgentPipe, connect_agent_pipe};
    use std::io::{BufRead, BufReader, Read};

    let folder = user_folder("pipe");
    let pipe = Arc::new(AgentPipe::open(None).expect("open the agent's pipe"));
    let name = pipe.name().to_owned();
    let server = McpServer::new(Arc::new(|| None), TOKEN);
    server.set_channel("t1");
    server.listen_pipe(pipe, Box::new(|_| true));

    let app = connect_agent_pipe(&name).expect("connect to the pipe");
    let mut refused = Vec::new();
    let _ = relay_pipe_with_config(
        Box::new(app),
        "guess",
        &McpBridgeConfig::default(),
        TWO_REQUESTS.as_bytes(),
        &mut refused,
    );
    assert!(refused.is_empty());

    let mut bridge = Command::new(env!("CARGO_BIN_EXE_hikarisub"))
        .args(["--mcp", "--channel", &name])
        .env("HIKARISUB_USER_DIR", &folder)
        .env(MCP_TOKEN_VARIABLE, TOKEN)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start hikarisub --mcp");
    let mut stdin = bridge.stdin.take().expect("the bridge's stdin");
    let mut stdout = BufReader::new(bridge.stdout.take().expect("the bridge's stdout"));
    writeln!(stdin, "{TWO_REQUESTS}").expect("write to the bridge");
    let mut answers = String::new();
    for _ in 0..2 {
        stdout.read_line(&mut answers).expect("an answer");
    }
    assert_eq!(answers.matches("AI sidecar isn't installed").count(), 2);
    drop(stdin);
    assert_eq!(stdout.read_to_string(&mut answers).expect("the end"), 0);
    assert!(bridge.wait().expect("the bridge ends").success());
    let _ = fs::remove_dir_all(&folder);
}

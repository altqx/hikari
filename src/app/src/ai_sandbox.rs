use hikari_ai::ApiCaller;
use hikari_ai::http_relay::{HttpRelay, RelayTarget};
use hikari_ai::sandbox::Sandbox;
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_os_hooks::OsSandbox;
use hikari_seams::{SandboxLauncher as _, SandboxProfile};
use serde_json::{Value, json};
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const SIDECAR: &str = r#"
port=$1 secret=$2
while read -r line; do
    [[ $line =~ \"id\":([0-9]+) ]] && id=${BASH_REMATCH[1]}
    if [[ $line == *'"method":"initialize"'* ]]; then
        printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"requiredApiVersion":1}}\n' "$id"
    elif [[ $line == *'"method":"probe"'* ]]; then
        probe=$id direct=refused file=refused relayed=failed
        (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null && direct=open
        (exec 3<"$secret") 2>/dev/null && file=open
        printf '{"jsonrpc":"2.0","id":77,"method":"_hikari/http.request","params":{"stream":"s","target":{"kind":"test"},"method":"GET","url":"http://127.0.0.1:%s/models","headers":[]}}\n' "$port"
    elif [[ $line == *'"method":"_hikari/http.response"'*'"status":200'* ]]; then
        relayed=ok
    elif [[ $id == 77 && $line != *'"method"'* ]]; then
        printf '{"jsonrpc":"2.0","id":%s,"result":{"direct":"%s","file":"%s","relayed":"%s","reply":%s}}\n' "$probe" "$direct" "$file" "$relayed" "$line"
    fi
done
"#;

fn note_skipped(test: &str, why: &str) {
    let line = format!("SKIPPED {test}: this machine can't enforce the sandbox: {why}\n");
    eprint!("{line}");
    if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        let _ = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(summary)
            .and_then(|mut file| file.write_all(line.as_bytes()));
    }
}

#[test]
fn a_confined_sidecar_reaches_a_server_only_through_the_relay() {
    let coverage = OsSandbox.system_coverage(false);
    if !coverage.complete() {
        return note_skipped("a_confined_sidecar", &coverage.missing);
    }
    let dir = std::env::temp_dir().join(format!("hikari-app-sandbox-{}", std::process::id()));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let secret = dir.join("secret.txt");
    std::fs::write(&secret, "x").unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let serving = std::thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        let mut request = [0u8; 2048];
        let read = stream.read(&mut request).unwrap_or(0);
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        String::from_utf8_lossy(&request[..read]).into_owned()
    });

    let host = AiSidecarHost::new(
        SidecarOptions {
            program: PathBuf::from("/usr/bin/bash"),
            arguments: vec![
                "-c".to_owned(),
                SIDECAR.to_owned(),
                "sidecar".to_owned(),
                port.to_string(),
                secret.to_string_lossy().into_owned(),
            ],
            working_directory: Some(work.clone()),
            hikari_api: Some(json!({})),
            sandbox: Some(Sandbox {
                profile: SandboxProfile {
                    name: "HikariSub.Test.Sidecar".to_owned(),
                    read_execute: vec![PathBuf::from("/usr/bin")],
                    read_write: vec![work],
                    ..SandboxProfile::default()
                },
                launcher: Arc::new(OsSandbox),
            }),
            ..SidecarOptions::default()
        },
        None,
        ApiCaller::new("ai", "AI", false),
    );
    let base = format!("http://127.0.0.1:{port}/");
    let relay = Arc::new(HttpRelay::with_system_network(Arc::new(
        move |_: &Value| Ok(RelayTarget::new(base.parse().unwrap(), "")),
    )));
    relay.attach(&host);
    let seen = host.request_sync("probe", Value::Null, Duration::from_secs(20));
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);

    let seen = seen.expect("probe answered");
    assert_eq!(seen["direct"], "refused", "{seen}");
    assert_eq!(seen["file"], "refused", "{seen}");
    assert_eq!(seen["relayed"], "ok", "{seen}");
    assert!(serving.join().unwrap().starts_with("GET /models"));
}

use std::ffi::OsString;
use std::io;
use std::time::Duration;

use hikari_ai::sandbox::{
    ProcessHandle, ProcessStart, SandboxCoverage, SandboxLauncher, SandboxProfile, StartedProcess,
};
use hikari_os_hooks::{
    ChildSetup, Coverage, Launcher, Network, PipedChild, Profile, system_coverage,
};

/// The platform's sandbox for the AI sidecar and the agents.
#[derive(Debug)]
pub(crate) struct OsSandbox;

struct Confined(PipedChild);

impl ProcessHandle for Confined {
    fn id(&self) -> u32 {
        self.0.id()
    }

    fn wait(&mut self) -> io::Result<i32> {
        self.0.wait()
    }

    fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
        self.0.wait_timeout(timeout)
    }

    fn kill_tree(&mut self) {
        self.0.kill_tree();
    }
}

fn network(allowed: bool) -> Network {
    if allowed { Network::Any } else { Network::None }
}

fn reported(coverage: &Coverage) -> SandboxCoverage {
    SandboxCoverage {
        files: coverage.files,
        network: coverage.network,
        missing: coverage.missing.clone(),
    }
}

fn launcher(profile: &SandboxProfile) -> Launcher {
    Launcher::new(Some(Profile {
        name: profile.name.clone(),
        read_execute: profile.read_execute.clone(),
        read: profile.read.clone(),
        read_write: profile.read_write.clone(),
        network: network(profile.network),
        low_rights_helper: profile.low_rights_helper.clone(),
    }))
}

impl SandboxLauncher for OsSandbox {
    fn system_coverage(&self, allowed: bool) -> SandboxCoverage {
        reported(&system_coverage(network(allowed)))
    }

    fn coverage(&self, profile: &SandboxProfile) -> SandboxCoverage {
        reported(launcher(profile).coverage())
    }

    fn start(&self, profile: &SandboxProfile, start: &ProcessStart) -> io::Result<StartedProcess> {
        let arguments: Vec<OsString> = start.arguments.iter().map(OsString::from).collect();
        let setup = ChildSetup {
            environment: start.environment.clone(),
            working_directory: start.working_directory.clone(),
        };
        let mut child = launcher(profile).start_piped(&start.program, &arguments, &setup)?;
        let missing = || io::Error::other("a standard stream wasn't piped");
        let stdin = child.stdin.take().ok_or_else(missing)?;
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let stderr = child.stderr.take().ok_or_else(missing)?;
        Ok(StartedProcess {
            handle: Box::new(Confined(child)),
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
        })
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use hikari_ai::ApiCaller;
    use hikari_ai::http_relay::{HttpRelay, RelayTarget};
    use hikari_ai::sandbox::Sandbox;
    use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
    use serde_json::{Value, json};
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::Arc;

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
}

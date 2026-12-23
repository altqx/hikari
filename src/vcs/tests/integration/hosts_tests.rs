use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hikari_seams::{CredentialStore, ServiceError};
use hikari_vcs::hosts::accounts::{
    DeviceCodeChallenge, DevicePollStatus, HOST_CREDENTIAL_SERVICE, TokenGrant, build_pkce_request,
    exchange_pkce_code, pkce_s256_challenge, poll_device_code, probe_unknown_host, sign_in,
    start_device_code,
};
use hikari_vcs::hosts::api::{HostsApiCaller, HostsApiContext, handle_hosts_operation};
use hikari_vcs::hosts::client::RestHostClient;
use hikari_vcs::hosts::discussion::{Blocked, EventKind, TextLine, Verdict};
use hikari_vcs::hosts::overview::{HeadBranch, Overview, ReviewState};
use hikari_vcs::hosts::repositories::NewRepository;
use hikari_vcs::hosts::review::{LineComment, NewReview};
use hikari_vcs::hosts::sign_in::{HostSignIn, HostSignIns, Keep};
use hikari_vcs::hosts::{
    CheckStatus, CreatePullRequest, GitHostClient, HostInstance, HostKind, HttpRequest,
    HttpResponse, HttpTransport, MergeMethod, PullRequestState, RemoteRepoRef, ReviewEvent,
    SignInMethod, parse_remote_url,
};
use hikari_vcs::{VcsFailure, VcsProblem};
use serde_json::json;

struct FakeCredentialStore {
    map: Mutex<HashMap<(String, String), String>>,
    is_full: AtomicBool,
}

impl FakeCredentialStore {
    fn new() -> Self {
        Self {
            map: Mutex::new(HashMap::new()),
            is_full: AtomicBool::new(false),
        }
    }
}

impl CredentialStore for FakeCredentialStore {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
        Ok(self
            .map
            .lock()
            .unwrap()
            .get(&(service.to_owned(), account.to_owned()))
            .cloned())
    }

    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), ServiceError> {
        if self.is_full.load(Ordering::SeqCst) {
            return Err(ServiceError::unsupported("full"));
        }
        self.map
            .lock()
            .unwrap()
            .insert((service.to_owned(), account.to_owned()), secret.to_owned());
        Ok(())
    }

    fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
        Ok(self
            .map
            .lock()
            .unwrap()
            .remove(&(service.to_owned(), account.to_owned()))
            .is_some())
    }
}

fn lock_folder() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sign-in-locks")
}

/// Pasted tokens kept in `creds`.
fn signed_in(creds: &Arc<FakeCredentialStore>, tokens: &[(&str, &str)]) -> Arc<HostSignIns> {
    let sign_ins = HostSignIns::new(creds.clone(), lock_folder());
    for (host, token) in tokens {
        let grant = TokenGrant::pasted(token);
        let sign_in = HostSignIn::new("ana".to_owned(), SignInMethod::Token, grant);
        sign_ins.save(host, &sign_in, Keep::Stored).unwrap();
    }
    Arc::new(sign_ins)
}

type ServerHandler =
    Arc<dyn Fn(&str, &str, &[(String, String)], &[u8]) -> (u16, String) + Send + Sync>;

struct FakeHttpServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FakeHttpServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&str, &str, &[(String, String)], &[u8]) -> (u16, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let handler: ServerHandler = Arc::new(handler);

        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let (method, path, headers, body) = read_http_request(&stream);
                        let (status, resp_body) = handler(&method, &path, &headers, &body);
                        let response = format!(
                            "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                            resp_body.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> String {
        format!("https://{}", self.addr)
    }
}

impl Drop for FakeHttpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(50));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn read_http_request(stream: &TcpStream) -> (String, String, Vec<(String, String)>, Vec<u8>) {
    let mut reader = BufReader::new(stream);
    let mut req_line = String::new();
    let _ = reader.read_line(&mut req_line);
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_owned();
    let path = parts.next().unwrap_or("/").to_owned();

    let mut headers = Vec::new();
    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.trim().split_once(':') {
            let key = k.trim().to_owned();
            let val = v.trim().to_owned();
            if key.eq_ignore_ascii_case("content-length") {
                content_len = val.parse().unwrap_or(0);
            }
            headers.push((key, val));
        }
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        let _ = reader.read_exact(&mut body);
    }
    (method, path, headers, body)
}

#[derive(Clone, Default)]
struct LoopbackTransport;

impl HttpTransport for LoopbackTransport {
    fn send(&self, request: HttpRequest) -> Result<HttpResponse, VcsFailure> {
        let rest = request.url.strip_prefix("https://").ok_or_else(|| {
            VcsFailure::new(VcsProblem::Failed, "test transport expects https://")
        })?;
        let (addr, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        let mut stream = TcpStream::connect(addr)
            .map_err(|e| VcsFailure::new(VcsProblem::Failed, format!("connect failed: {e}")))?;
        let mut wire = format!(
            "{} {} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n",
            request.method, path
        );
        for (k, v) in &request.headers {
            wire.push_str(&format!("{k}: {v}\r\n"));
        }
        let body = request.body.unwrap_or_default();
        if !body.is_empty() {
            wire.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        wire.push_str("\r\n");
        stream
            .write_all(wire.as_bytes())
            .and_then(|_| stream.write_all(&body))
            .map_err(|e| VcsFailure::new(VcsProblem::Failed, format!("write failed: {e}")))?;

        let mut raw = Vec::new();
        stream
            .read_to_end(&mut raw)
            .map_err(|e| VcsFailure::new(VcsProblem::Failed, format!("read failed: {e}")))?;
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or_else(|| VcsFailure::new(VcsProblem::Failed, "malformed HTTP response"))?;
        let head = String::from_utf8_lossy(&raw[..split]);
        let mut lines = head.lines();
        let status: u16 = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(500);
        let headers = lines
            .filter_map(|l| {
                let (k, v) = l.split_once(':')?;
                Some((k.trim().to_owned(), v.trim().to_owned()))
            })
            .collect();
        Ok(HttpResponse {
            status,
            headers,
            body: raw[split + 4..].to_vec(),
        })
    }
}

#[test]
fn remote_url_parser_handles_https_ssh_scp_and_nested_gitlab_groups() {
    let gh = parse_remote_url("https://github.com/altqx/hikari.git").unwrap();
    assert_eq!(gh.host, "github.com");
    assert_eq!(gh.owner, "altqx");
    assert_eq!(gh.repo, "hikari");

    let scp = parse_remote_url("git@codeberg.org:team/subs.git").unwrap();
    assert_eq!(scp.host, "codeberg.org");
    assert_eq!(scp.owner, "team");
    assert_eq!(scp.repo, "subs");

    let gl = parse_remote_url("ssh://git@gitlab.example.org:2222/group/sub/show.git").unwrap();
    assert_eq!(gl.host, "gitlab.example.org");
    assert_eq!(gl.owner, "group/sub");
    assert_eq!(gl.repo, "show");
    assert_eq!(gl.full_path, "group/sub/show");
}

#[test]
fn pkce_s256_matches_rfc_7636_appendix_b_vector() {
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    assert_eq!(pkce_s256_challenge(verifier), expected);

    let req = build_pkce_request(
        "https://codeberg.org/login/oauth/authorize",
        "hikari-client",
        "http://127.0.0.1:41234/callback",
        "write:repository read:user",
    )
    .unwrap();
    assert!(req.authorize_url.contains("code_challenge_method=S256"));
    assert_eq!(pkce_s256_challenge(&req.verifier), req.challenge);
}

#[test]
fn unknown_host_probe_identifies_gitlab_401_forgejo_and_ghes() {
    let transport = LoopbackTransport;

    let gl401 = FakeHttpServer::start(|_, path, _, _| match path {
        "/api/v4/version" => (401, r#"{"message":"401 Unauthorized"}"#.to_owned()),
        _ => (404, "{}".to_owned()),
    });
    let r = probe_unknown_host(&transport, &gl401.base_url())
        .unwrap()
        .unwrap();
    assert_eq!(r.kind, HostKind::GitLab);
    assert!(r.requires_sign_in);

    let fj = FakeHttpServer::start(|_, path, _, _| match path {
        "/api/v1/version" => (200, r#"{"version":"9.0.1"}"#.to_owned()),
        _ => (404, "{}".to_owned()),
    });
    let r = probe_unknown_host(&transport, &fj.base_url())
        .unwrap()
        .unwrap();
    assert_eq!(r.kind, HostKind::Forgejo);
    assert_eq!(r.version.as_deref(), Some("9.0.1"));

    let ghes = FakeHttpServer::start(|_, path, _, _| match path {
        "/api/v3/meta" => (
            200,
            r#"{"verifiable_password_authentication":false,"installed_version":"3.14.0"}"#
                .to_owned(),
        ),
        _ => (404, "{}".to_owned()),
    });
    let r = probe_unknown_host(&transport, &ghes.base_url())
        .unwrap()
        .unwrap();
    assert_eq!(r.kind, HostKind::GitHub);
    assert_eq!(r.version.as_deref(), Some("3.14.0"));
}

#[test]
fn device_code_pkce_and_keychain_signin_store_tokens_only_in_credential_store() {
    let poll_count = Arc::new(Mutex::new(0u32));
    let poll_clone = Arc::clone(&poll_count);
    let server = FakeHttpServer::start(move |method, path, headers, _| match (method, path) {
        ("POST", "/login/device/code") => (
            200,
            json!({
                "device_code": "dev-123",
                "user_code": "ABCD-1234",
                "verification_uri": "https://github.com/login/device",
                "expires_in": 900,
                "interval": 5
            })
            .to_string(),
        ),
        ("POST", "/login/oauth/access_token") => {
            let mut n = poll_clone.lock().unwrap();
            *n += 1;
            if *n == 1 {
                (200, json!({"error": "authorization_pending"}).to_string())
            } else {
                (
                    200,
                    json!({"access_token": "gho_secret_tok", "scope": "repo read:user"})
                        .to_string(),
                )
            }
        }
        ("POST", "/oauth/pkce/token") => (
            200,
            json!({"access_token": "fj_pkce_tok", "scope": "write:repository"}).to_string(),
        ),
        ("GET", "/user") => {
            let auth = headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.as_str());
            if auth == Some("Bearer gho_secret_tok") {
                (200, json!({"login": "ana"}).to_string())
            } else {
                (401, "{}".to_owned())
            }
        }
        _ => (404, "{}".to_owned()),
    });

    let transport = LoopbackTransport;
    let challenge = start_device_code(
        &transport,
        &format!("{}/login/device/code", server.base_url()),
        "cid",
        "repo read:user",
    )
    .unwrap()
    .unwrap();
    assert_eq!(challenge.user_code, "ABCD-1234");

    assert_eq!(
        poll_device_code(
            &transport,
            &format!("{}/login/oauth/access_token", server.base_url()),
            "cid",
            &challenge.device_code
        )
        .unwrap(),
        DevicePollStatus::Pending
    );
    let DevicePollStatus::Authorized(grant) = poll_device_code(
        &transport,
        &format!("{}/login/oauth/access_token", server.base_url()),
        "cid",
        &challenge.device_code,
    )
    .unwrap() else {
        panic!("expected authorized");
    };
    assert_eq!(grant.access_token, "gho_secret_tok");

    let pkce = exchange_pkce_code(
        &transport,
        &format!("{}/oauth/pkce/token", server.base_url()),
        "cid",
        "http://127.0.0.1/cb",
        "code-1",
        "ver-1",
    )
    .unwrap();
    assert_eq!(pkce.access_token, "fj_pkce_tok");

    let creds = Arc::new(FakeCredentialStore::new());
    let sign_ins = signed_in(&creds, &[]);
    let instance = HostInstance {
        host: "github.example".to_owned(),
        kind: HostKind::GitHub,
        api_url: server.base_url(),
        client_id: None,
    };
    let account = sign_in(
        &transport,
        &sign_ins,
        &instance,
        grant,
        SignInMethod::DeviceCode,
        Keep::Stored,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(account.username, "ana");
    let serialized = serde_json::to_string(&account).unwrap();
    assert!(!serialized.contains("gho_secret_tok"));
    let stored = || {
        creds
            .read(HOST_CREDENTIAL_SERVICE, "github.example")
            .unwrap()
    };
    assert!(stored().unwrap().contains("gho_secret_tok"));
    assert!(sign_ins.sign_out("github.example").unwrap());
    assert_eq!(stored(), None);
}

#[test]
fn github_client_and_hosts_api_work_without_leaking_tokens() {
    let server = FakeHttpServer::start(|method, path, headers, _| {
        let auth = headers
            .iter()
            .find(|(k, _)| {
                k.eq_ignore_ascii_case("authorization") || k.eq_ignore_ascii_case("private-token")
            })
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        match (method, path) {
            ("POST", "/gh/repos/altqx/hikari/pulls") => (
                201,
                json!({
                    "number": 43,
                    "title": "New PR",
                    "state": "open",
                    "draft": true,
                    "user": {"login": "ana"},
                    "head": {"ref": "feat", "sha": "def456"},
                    "base": {"ref": "main"},
                    "html_url": "https://github.com/altqx/hikari/pull/43"
                })
                .to_string(),
            ),
            ("POST", "/gh/graphql") if auth == "Bearer gh-tok" => {
                let open = json!([{"number": 42, "state": "OPEN"}]);
                let data = json!({"repository": {"open": {"nodes": open}}});
                (200, json!({ "data": data }).to_string())
            }
            _ => (404, format!(r#"{{"missing":"{method} {path}"}}"#)),
        }
    });

    let sign_ins = signed_in(
        &Arc::new(FakeCredentialStore::new()),
        &[("github.com", "gh-tok")],
    );

    let gh = RestHostClient::new(
        HostInstance {
            host: "github.com".to_owned(),
            kind: HostKind::GitHub,
            api_url: format!("{}/gh", server.base_url()),
            client_id: None,
        },
        LoopbackTransport,
        sign_ins.clone(),
    );
    let repo = parse_remote_url("https://github.com/altqx/hikari.git").unwrap();
    let created = gh
        .create_pull_request(
            &repo,
            &CreatePullRequest {
                title: "New PR".to_owned(),
                body: "".to_owned(),
                head_branch: "feat".to_owned(),
                head_repository: None,
                base_branch: "main".to_owned(),
                draft: true,
            },
        )
        .unwrap();
    assert_eq!(created.number, 43);

    let accounts = vec![hikari_vcs::hosts::HostAccount {
        host: "github.com".to_owned(),
        kind: HostKind::GitHub,
        api_url: format!("{}/gh", server.base_url()),
        username: "ana".to_owned(),
        sign_in_method: SignInMethod::Token,
        scopes: vec!["repo".to_owned()],
    }];
    let api_ctx = HostsApiContext {
        accounts: &accounts,
        client: Some(&gh),
        default_repo: Some(&repo),
    };
    let denied = HostsApiCaller {
        id: "plugin:foo".to_owned(),
        hosts: false,
    };
    assert_eq!(
        handle_hosts_operation(&api_ctx, &denied, "hosts.instances", &json!({}))
            .unwrap_err()
            .code,
        "not_granted"
    );

    let granted = HostsApiCaller {
        id: "plugin:foo".to_owned(),
        hosts: true,
    };
    let inst = handle_hosts_operation(&api_ctx, &granted, "hosts.instances", &json!({})).unwrap();
    assert!(!inst.to_string().contains("gh-tok"));
    assert_eq!(inst["instances"][0]["username"], "ana");

    let api_prs =
        handle_hosts_operation(&api_ctx, &granted, "hosts.pull_requests", &json!({})).unwrap();
    assert_eq!(api_prs["pull_requests"][0]["number"], 42);
}

#[derive(Default)]
struct CountingRejectTransport {
    calls: Arc<AtomicUsize>,
}

impl HttpTransport for CountingRejectTransport {
    fn send(&self, _request: HttpRequest) -> Result<HttpResponse, VcsFailure> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(VcsFailure::new(
            VcsProblem::Failed,
            "unexpected network request",
        ))
    }
}

#[test]
fn rejects_path_traversal_and_cross_host_remote_urls() {
    for bad in [
        "https://github.com/../evil/repo",
        "https://github.com/owner/..",
        "https://github.com/owner/.",
        "https://github.com/owner/..git",
        "https://github.com/owner/...git",
        "https://github.com/owner/repo?foo=bar",
        "https://github.com/owner/repo#frag",
        "https://github.com/owner//repo",
        "https://github.com/owner/repo\n",
        "https://github.com/owner/re po",
        "https://github.com/owner\\repo/name",
        "https://evil?host/owner/repo",
    ] {
        assert!(
            parse_remote_url(bad).is_none(),
            "expected parse_remote_url to reject {bad:?}"
        );
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let sign_ins = signed_in(
        &Arc::new(FakeCredentialStore::new()),
        &[("github.com", "gh-secret"), ("gitlab.example", "gl-secret")],
    );

    let gh = RestHostClient::new(
        HostInstance::github_com(),
        CountingRejectTransport {
            calls: Arc::clone(&calls),
        },
        sign_ins.clone(),
    );
    let valid_repo = parse_remote_url("https://github.com/altqx/hikari.git").unwrap();

    let cross_host = parse_remote_url("https://evil.example/altqx/hikari.git").unwrap();
    assert!(gh.open_pull_requests(&cross_host).is_err());
    assert!(gh.set_resolved(&cross_host, 1, "PRRT_1", true).is_err());

    let bad_owner = RemoteRepoRef {
        host: "github.com".to_owned(),
        owner: "../admin".to_owned(),
        repo: "hikari".to_owned(),
        full_path: "../admin/hikari".to_owned(),
    };
    assert!(gh.open_pull_requests(&bad_owner).is_err());

    let bad_repo = RemoteRepoRef {
        host: "github.com".to_owned(),
        owner: "altqx".to_owned(),
        repo: "hikari?state=all#".to_owned(),
        full_path: "altqx/hikari?state=all#".to_owned(),
    };
    assert!(gh.open_pull_requests(&bad_repo).is_err());

    for payload in [
        "",
        ".",
        "..",
        "../../../../user/keys#",
        "abc?foo=bar",
        "abc#frag",
        "abc/def",
        "abc\ndef",
    ] {
        assert!(gh.checks_of(&valid_repo, payload).is_err());
        assert!(gh.run_failed_checks_again(&valid_repo, payload).is_err());
        assert!(gh.set_resolved(&valid_repo, 1, payload, true).is_err());
    }

    let gl = RestHostClient::new(
        HostInstance {
            host: "gitlab.example".to_owned(),
            kind: HostKind::GitLab,
            api_url: "https://gitlab.example/api/v4".to_owned(),
            client_id: None,
        },
        CountingRejectTransport {
            calls: Arc::clone(&calls),
        },
        sign_ins,
    );
    let bad_gl = RemoteRepoRef {
        host: "gitlab.example".to_owned(),
        owner: "team/..".to_owned(),
        repo: "show".to_owned(),
        full_path: "team/../show".to_owned(),
    };
    assert!(gl.open_pull_requests(&bad_gl).is_err());

    let granted = HostsApiCaller {
        id: "plugin:untrusted".to_owned(),
        hosts: true,
    };
    let ctx_with_default = HostsApiContext {
        accounts: &[],
        client: Some(&gh),
        default_repo: Some(&valid_repo),
    };
    assert_eq!(
        handle_hosts_operation(
            &ctx_with_default,
            &granted,
            "hosts.checks_rerun",
            &json!({"ref": "../../../../user/keys#"})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    assert_eq!(
        handle_hosts_operation(
            &ctx_with_default,
            &granted,
            "hosts.pull_requests",
            &json!({"remote_url": "https://evil.example/altqx/hikari.git"})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    let ctx_no_default = HostsApiContext {
        accounts: &[],
        client: Some(&gh),
        default_repo: None,
    };
    assert!(
        handle_hosts_operation(
            &ctx_no_default,
            &granted,
            "hosts.pull_requests",
            &json!({"remote_url": "https://evil.example/altqx/hikari.git"})
        )
        .is_err()
    );

    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no authenticated request may be sent for invalid or cross-host inputs"
    );
}

#[test]
fn percent_encodes_interpolated_path_segments() {
    let seen_paths = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_clone = Arc::clone(&seen_paths);
    let server = FakeHttpServer::start(move |_, path, _, _| {
        seen_clone.lock().unwrap().push(path.to_owned());
        (200, json!({"check_runs": []}).to_string())
    });
    let sign_ins = signed_in(&Arc::new(FakeCredentialStore::new()), &[]);
    let gh = RestHostClient::new(
        HostInstance {
            host: "github.com".to_owned(),
            kind: HostKind::GitHub,
            api_url: server.base_url(),
            client_id: None,
        },
        LoopbackTransport,
        sign_ins,
    );
    let repo = RemoteRepoRef {
        host: "github.com".to_owned(),
        owner: "team+one".to_owned(),
        repo: "sub%2e%2e".to_owned(),
        full_path: "team+one/sub%2e%2e".to_owned(),
    };
    gh.close(&repo, 1).unwrap();
    let paths = seen_paths.lock().unwrap();
    assert_eq!(
        paths.as_slice(),
        &["/repos/team%2Bone/sub%252e%252e/pulls/1",]
    );
}

#[test]
fn rejects_non_https_origins_and_api_urls() {
    let calls = Arc::new(AtomicUsize::new(0));
    let transport = CountingRejectTransport {
        calls: Arc::clone(&calls),
    };

    for bad_origin in [
        "http://git.example.com",
        "http://127.0.0.1:8080",
        "ftp://git.example.com",
        "https://user:pass@git.example.com",
        "https://git.example.com bad",
        "https://git.example.com\r\n",
        "https://git.example.com/subpath",
        "https://git.example.com?q=1",
        "https://git.example.com#frag",
        "",
    ] {
        assert!(
            probe_unknown_host(&transport, bad_origin).is_err(),
            "expected probe_unknown_host to reject {bad_origin:?}"
        );
    }

    let creds = Arc::new(FakeCredentialStore::new());
    let http_instance = HostInstance {
        host: "git.example.com".to_owned(),
        kind: HostKind::GitHub,
        api_url: "http://git.example.com/api/v3".to_owned(),
        client_id: None,
    };
    let sign_ins = signed_in(&creds, &[]);
    assert!(
        sign_in(
            &transport,
            &sign_ins,
            &http_instance,
            TokenGrant::pasted("secret-tok"),
            SignInMethod::Token,
            Keep::Stored,
            &AtomicBool::new(false),
        )
        .is_err()
    );
    assert_eq!(sign_ins.read("git.example.com").unwrap(), None);

    let client = RestHostClient::new(
        http_instance,
        CountingRejectTransport {
            calls: Arc::clone(&calls),
        },
        sign_ins,
    );
    let repo = parse_remote_url("https://git.example.com/altqx/hikari.git").unwrap();
    assert!(client.open_pull_requests(&repo).is_err());

    assert!(start_device_code(&transport, "http://git.example.com/device", "cid", "repo").is_err());
    assert!(poll_device_code(&transport, "http://git.example.com/token", "cid", "dev").is_err());
    assert!(
        build_pkce_request(
            "http://git.example.com/oauth/authorize",
            "cid",
            "http://127.0.0.1/cb",
            "repo"
        )
        .is_err()
    );
    assert!(
        exchange_pkce_code(
            &transport,
            "http://git.example.com/oauth/token",
            "cid",
            "http://127.0.0.1/cb",
            "code",
            "ver"
        )
        .is_err()
    );

    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn redacts_secrets_in_debug_and_http_error_excerpts() {
    let mut grant = TokenGrant::pasted("gho_super_secret_token_999");
    grant.refresh_token = Some("ghr_super_secret_token_999".to_owned());
    let signed_in_as = HostSignIn::new("ana".to_owned(), SignInMethod::Token, grant.clone());
    assert!(!format!("{signed_in_as:?}").contains("secret_token_999"));
    let poll = DevicePollStatus::Authorized(grant);
    let poll_dbg = format!("{poll:?}");
    assert!(!poll_dbg.contains("secret_token_999"));
    assert!(poll_dbg.contains("[redacted]"));

    let pkce = build_pkce_request(
        "https://codeberg.org/login/oauth/authorize",
        "hikari-client",
        "http://127.0.0.1:41234/callback",
        "read:user",
    )
    .unwrap();
    let pkce_dbg = format!("{pkce:?}");
    assert!(!pkce_dbg.contains(&pkce.verifier));
    assert!(pkce_dbg.contains("[redacted]"));

    let challenge = DeviceCodeChallenge {
        device_code: "dev_secret_code_123".to_owned(),
        user_code: "ABCD-1234".to_owned(),
        verification_uri: "https://github.com/login/device".to_owned(),
        expires_in: 900,
        interval: 5,
    };
    let challenge_dbg = format!("{challenge:?}");
    assert!(!challenge_dbg.contains("dev_secret_code_123"));
    assert!(challenge_dbg.contains("[redacted]"));

    let token = "gho_echoed_secret_token_xyz";
    let padding = "x".repeat(230);
    let server = FakeHttpServer::start(move |_, _, _, _| {
        (500, format!("echo {token} {padding} tail {token}"))
    });
    let sign_ins = signed_in(
        &Arc::new(FakeCredentialStore::new()),
        &[("github.com", token)],
    );
    let gh = RestHostClient::new(
        HostInstance {
            host: "github.com".to_owned(),
            kind: HostKind::GitHub,
            api_url: server.base_url(),
            client_id: None,
        },
        LoopbackTransport,
        sign_ins,
    );
    let repo = parse_remote_url("https://github.com/altqx/hikari.git").unwrap();
    let err = gh.open_pull_requests(&repo).unwrap_err();
    assert!(!err.message.contains(token));
    assert!(!err.message.contains("gho_echoed"));
    assert!(err.message.contains("[redacted]"));
}

fn site(server: &FakeHttpServer, kind: HostKind) -> HostInstance {
    HostInstance {
        host: "git.example".to_owned(),
        kind,
        api_url: server.base_url(),
        client_id: Some("cid".to_owned()),
    }
}

fn grant(access: &str, refresh: &str, expires_in: u64) -> TokenGrant {
    TokenGrant {
        refresh_token: Some(refresh.to_owned()),
        expires_in: Some(expires_in),
        ..TokenGrant::pasted(access)
    }
}

/// Takes `refresh-1` once, as Forgejo and GitLab do, and gives `access-2` for it.
fn site_that_renews_once(status_before: u16) -> (FakeHttpServer, Arc<AtomicUsize>) {
    let renewals = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&renewals);
    let server = FakeHttpServer::start(move |_, path, _, body| {
        assert_eq!(path, "/login/oauth/access_token");
        let form = String::from_utf8_lossy(body);
        if status_before != 200 {
            (status_before, "{}".to_owned())
        } else if form.contains("refresh_token=refresh-1&")
            && seen.fetch_add(1, Ordering::SeqCst) == 0
        {
            let next = json!({
                "access_token": "access-2", "refresh_token": "refresh-2", "expires_in": 3600
            });
            (200, next.to_string())
        } else {
            (400, json!({"error": "invalid_grant"}).to_string())
        }
    });
    (server, renewals)
}

#[test]
fn copies_that_share_a_store_renew_an_ending_token_once_and_a_dead_one_signs_out() {
    let (server, renewals) = site_that_renews_once(200);
    let instance = site(&server, HostKind::Forgejo);
    let creds = Arc::new(FakeCredentialStore::new());
    let ending = HostSignIn::new(
        "ana".to_owned(),
        SignInMethod::BrowserPkce,
        grant("access-1", "refresh-1", 0),
    );
    let copies = [(); 4].map(|()| HostSignIns::new(creds.clone(), lock_folder()));
    copies[0]
        .save("git.example", &ending, Keep::Stored)
        .unwrap();

    thread::scope(|scope| {
        for copy in &copies {
            scope.spawn(|| {
                let now = copy.current(&LoopbackTransport, &instance).unwrap();
                assert_eq!(now.unwrap().access_token(), "access-2");
            });
        }
    });
    assert_eq!(renewals.load(Ordering::SeqCst), 1);

    let renewed = copies[1].read("git.example").unwrap().unwrap();
    let ended = copies[2].replace(&LoopbackTransport, &instance, &renewed);
    assert_eq!(ended.unwrap_err().problem, VcsProblem::SignInNeeded);
    assert_eq!(copies[3].read("git.example").unwrap(), None);
}

#[test]
fn a_site_that_is_down_keeps_the_sign_in_and_a_full_store_keeps_the_new_one_in_memory() {
    let ending = HostSignIn::new(
        "ana".to_owned(),
        SignInMethod::BrowserPkce,
        grant("access-1", "refresh-1", 0),
    );
    let (down, _) = site_that_renews_once(503);
    let sign_ins = signed_in(&Arc::new(FakeCredentialStore::new()), &[]);
    sign_ins.save("git.example", &ending, Keep::Stored).unwrap();
    let failure = sign_ins
        .current(&LoopbackTransport, &site(&down, HostKind::Forgejo))
        .unwrap_err();
    assert_eq!(failure.problem, VcsProblem::Failed);
    assert_eq!(sign_ins.read("git.example").unwrap(), Some(ending.clone()));

    let creds = Arc::new(FakeCredentialStore::new());
    let sign_ins = signed_in(&creds, &[]);
    sign_ins.save("git.example", &ending, Keep::Stored).unwrap();
    creds.is_full.store(true, Ordering::SeqCst);
    let (server, _) = site_that_renews_once(200);
    let instance = site(&server, HostKind::Forgejo);
    for _ in 0..2 {
        let now = sign_ins.current(&LoopbackTransport, &instance).unwrap();
        assert_eq!(now.unwrap().access_token(), "access-2");
    }
    assert!(sign_ins.is_only_in_memory("git.example"));
}

#[test]
fn each_kind_of_token_goes_out_as_its_site_wants_it() {
    let sign_in = |method| HostSignIn::new("ana".to_owned(), method, TokenGrant::pasted("tok"));
    let bearer = ("Authorization", "Bearer tok");
    for (kind, method, header, git_user) in [
        (HostKind::GitHub, SignInMethod::Token, bearer, "ana"),
        (HostKind::GitHub, SignInMethod::DeviceCode, bearer, "ana"),
        (
            HostKind::GitLab,
            SignInMethod::Token,
            ("PRIVATE-TOKEN", "tok"),
            "ana",
        ),
        (HostKind::GitLab, SignInMethod::DeviceCode, bearer, "oauth2"),
        (
            HostKind::Forgejo,
            SignInMethod::Token,
            ("Authorization", "token tok"),
            "ana",
        ),
        (HostKind::Forgejo, SignInMethod::BrowserPkce, bearer, "ana"),
    ] {
        let signed_in = sign_in(method);
        let (name, value) = signed_in.header(kind);
        assert_eq!((&*name, &*value), header, "{kind:?} {method:?}");
        assert_eq!(signed_in.for_git(kind), (git_user, "tok"));
    }
}

#[test]
fn git_gets_a_token_only_for_the_exact_site_and_a_sign_in_never_asks_for_every_right() {
    let gitlab = HostInstance::gitlab_com();
    for (address, is_at) in [
        ("https://gitlab.com", true),
        ("https://GitLab.com:443/group/a.git", true),
        ("https://gitlab.com:8443", false),
        ("http://gitlab.com", false),
        ("https://gitlab.com.example", false),
        ("https://lfs.gitlab.com", false),
        ("https://gitlab.com@evil.example", false),
    ] {
        assert_eq!(gitlab.is_at(address), is_at, "{address}");
    }
    assert!(HostInstance::github_com().is_at("https://github.com"));

    for instance in [
        HostInstance::github_com(),
        HostInstance::gitlab_com(),
        HostInstance::codeberg_org(),
    ] {
        assert!(!instance.scopes().trim().is_empty());
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let transport = CountingRejectTransport {
        calls: Arc::clone(&calls),
    };
    let everything = " ";
    assert!(start_device_code(&transport, "https://a.example/d", "cid", everything).is_err());
    assert!(
        build_pkce_request(
            "https://a.example/o",
            "cid",
            "http://127.0.0.1/cb",
            everything
        )
        .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn a_request_with_a_revoked_token_is_sent_again_with_a_new_one() {
    let server = FakeHttpServer::start(|method, path, headers, _| {
        if method == "POST" {
            assert_eq!(path, "/login/oauth/access_token");
            return (200, json!({"access_token": "access-2"}).to_string());
        }
        let is_new = headers.iter().any(|(_, value)| value == "Bearer access-2");
        (if is_new { 200 } else { 401 }, "[]".to_owned())
    });
    let sign_ins = signed_in(&Arc::new(FakeCredentialStore::new()), &[]);
    let revoked = HostSignIn::new(
        "ana".to_owned(),
        SignInMethod::BrowserPkce,
        grant("access-1", "refresh-1", 3600),
    );
    sign_ins
        .save("git.example", &revoked, Keep::Stored)
        .unwrap();
    let client = RestHostClient::new(
        site(&server, HostKind::Forgejo),
        LoopbackTransport,
        Arc::clone(&sign_ins),
    );
    let repo = parse_remote_url("https://git.example/ana/signs.git").unwrap();
    assert!(client.open_pull_requests(&repo).unwrap().is_empty());
    let kept = sign_ins.read("git.example").unwrap().unwrap();
    assert_eq!(kept.access_token(), "access-2");
}

#[test]
fn repositories_are_listed_page_by_page_and_created_where_the_user_chose() {
    let server = FakeHttpServer::start(|method, path, headers, body| {
        let host = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("host"));
        let here = format!("https://{}", host.map_or("", |(_, host)| host));
        let repo = |name: &str, site: &str| json!({ "full_name": name, "clone_url": format!("{site}/{name}.git"), "description": null });
        let answer = match (method, path) {
            ("GET", "/api/v1/user/repos?limit=50&page=1") => (0..50)
                .map(|n| repo(&format!("ana/show-{n}"), &here))
                .collect(),
            ("GET", "/api/v1/user/repos?limit=50&page=2") => {
                json!([
                    repo("ana/last", &here),
                    repo("ana/fake", "https://evil.example")
                ])
            }
            ("GET", "/api/v1/user/orgs?limit=50&page=1") => json!([{ "username": "fansub" }]),
            ("POST", "/api/v1/orgs/fansub/repos" | "/api/v1/user/repos") => {
                let asked: serde_json::Value = serde_json::from_slice(body).unwrap();
                assert_eq!(
                    (&asked["name"], &asked["private"]),
                    (&json!("signs"), &json!(true))
                );
                let owner = path.trim_end_matches("/repos").rsplit('/').next().unwrap();
                repo(&format!("{owner}/signs"), &here)
            }
            _ => return (404, "{}".to_owned()),
        };
        (200, answer.to_string())
    });
    let instance = HostInstance {
        api_url: format!("{}/api/v1", server.base_url()),
        ..site(&server, HostKind::Forgejo)
    };
    let sign_ins = signed_in(
        &Arc::new(FakeCredentialStore::new()),
        &[("git.example", "tok")],
    );
    let client = RestHostClient::new(instance, LoopbackTransport, sign_ins);

    let found = client.list_repositories().unwrap();
    assert_eq!((found.len(), &*found[50].name), (51, "ana/last"));

    let owners = client.list_owners("ana").unwrap();
    let made = owners.into_iter().map(|owner| {
        let new = NewRepository {
            owner,
            name: "signs".to_owned(),
            description: String::new(),
            is_private: true,
        };
        client.create_repository(&new).unwrap().name
    });
    assert_eq!(made.collect::<Vec<_>>(), ["user/signs", "fansub/signs"]);
}

/// Answers like github.com, GitLab's free edition or Codeberg, and notes what was run again.
fn site_with_pull_requests(kind: HostKind, asked: Arc<Mutex<Vec<String>>>) -> FakeHttpServer {
    let github = |number: u64, state: &str, branch: &str, from: &str| {
        json!({
            "number": number, "title": "Signs", "state": state, "isDraft": number == 5,
            "createdAt": "2026-12-22T12:00:00Z", "author": {"login": "bo"},
            "headRefName": branch, "headRefOid": "c0ffee", "headRepository": {"nameWithOwner": from},
            "reviewDecision": "REVIEW_REQUIRED",
            "latestOpinionatedReviews": {"nodes": [{"state": "APPROVED"}]},
            "baseRef": {"refUpdateRule": {"requiredApprovingReviewCount": 2}},
            "statusCheckRollup": {"state": "PENDING"},
        })
    };
    let gitlab = |number: &str, review: &str| {
        json!({
            "iid": number, "title": "Signs", "state": "opened",
            "sourceBranch": "signs", "sourceProject": {"fullPath": "team/show"},
            "approvedBy": {"nodes": [{"username": "cy"}]},
            "reviewers": {"nodes": [
                {"username": "ana", "mergeRequestInteraction": {"reviewState": review}},
            ]},
            "headPipeline": {"status": "FAILED"},
        })
    };
    let forgejo = |number: u64, user: &str, reviewer: &str| {
        json!({
            "number": number, "title": "Signs", "state": "open", "user": {"login": user},
            "created_at": "2026-12-22T13:00:00+01:00", "updated_at": "1",
            "head": {"ref": "signs", "sha": "c0ffee", "repo": {"full_name": "Team/Show"}},
            "requested_reviewers": [{"login": reviewer}],
        })
    };
    FakeHttpServer::start(move |method, path, _, body| {
        let body: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
        let query = body["query"].as_str().unwrap_or_default();
        let answer = match (kind, path) {
            (HostKind::GitHub, "/graphql") if query.contains("contexts") => json!({"data": {
                "repository": {"viewerPermission": "WRITE", "object": {"statusCheckRollup": {"contexts": {
                    "nodes": [
                        {"name": "build", "status": "COMPLETED", "conclusion": "FAILURE",
                         "detailsUrl": "https://github.com/run/7", "startedAt": "2026-12-22T12:00:00Z",
                         "completedAt": "2026-12-22T12:01:00Z",
                         "checkSuite": {"workflowRun": {"databaseId": 7}}},
                        {"name": "test", "status": "COMPLETED", "conclusion": "TIMED_OUT",
                         "checkSuite": {"workflowRun": {"databaseId": 7}}},
                        {"context": "other-ci", "state": "FAILURE", "targetUrl": "file:///etc/passwd"},
                    ]
                }}}},
            }}),
            (HostKind::GitHub, "/graphql") => {
                let is_first = body["variables"]["isFirst"] == true;
                let page = if is_first { 5 } else { 4 };
                assert_eq!(body["variables"]["after"].is_null(), is_first);
                json!({
                    "errors": [{"type": "FORBIDDEN", "message": "not for this token"}],
                    "data": {
                        "repository": {
                            "defaultBranchRef": {"name": "main"},
                            "open": {
                                "pageInfo": {"hasNextPage": is_first, "endCursor": "next"},
                                "nodes": [github(page, "OPEN", "signs", "team/show")],
                            },
                            "branch": {"nodes": [
                                github(9, "OPEN", "signs", "somebody/show"),
                                github(8, "MERGED", "signs", "Team/show"),
                            ]},
                        },
                        "waiting": {"nodes": [github(4, "OPEN", "signs", "team/show")]},
                        "yours": {"nodes": []},
                    },
                })
            }
            (HostKind::GitLab, "/graphql") if query.contains("approvalsRequired") => {
                json!({"errors": [{"message": "Field 'approvalsRequired' doesn't exist"}]})
            }
            (HostKind::GitLab, "/graphql") if query.contains("pipelineRetry") => {
                asked
                    .lock()
                    .unwrap()
                    .push(body["variables"]["run"].to_string());
                json!({"data": {"pipelineRetry": {"errors": []}}})
            }
            (HostKind::GitLab, "/graphql") if query.contains("updatePipeline") => {
                json!({"data": {
                    "project": {"mergeRequest": {"headPipeline": {
                        "id": "gid://gitlab/Ci::Pipeline/3", "retryable": true,
                        "userPermissions": {"updatePipeline": true},
                        "jobs": {"nodes": [
                            {"name": "lint", "status": "FAILED", "allowFailure": true},
                            {"name": "test", "status": "FAILED", "webPath": "/team/show/-/jobs/1"},
                        ]},
                    }}},
                }})
            }
            (HostKind::GitLab, "/graphql") => json!({"data": {"project": {
                "repository": {"rootRef": "main"},
                "open": {"nodes": [gitlab("4", "UNREVIEWED"), gitlab("5", "APPROVED")]},
                "branch": {"nodes": [gitlab("4", "UNREVIEWED")]},
                "waiting": {"nodes": [gitlab("4", "UNREVIEWED"), gitlab("5", "APPROVED")]},
                "yours": {"nodes": []},
            }}}),
            (HostKind::Forgejo, "/repos/team/show") => {
                json!({"default_branch": "main", "permissions": {"push": true}})
            }
            (HostKind::Forgejo, "/repos/team/show/pulls?state=open&limit=50&page=1") => {
                json!([forgejo(5, "ana", "bo"), forgejo(4, "bo", "ana")])
            }
            (HostKind::Forgejo, "/repos/team/show/commits/c0ffee/status?limit=1") => {
                json!({"state": "success", "total_count": 1})
            }
            (HostKind::Forgejo, "/repos/team/show/pulls/4/reviews?limit=50&page=1") => json!([
                {"official": true, "state": "REQUEST_CHANGES", "user": {"login": "cy"}},
                {"official": true, "state": "APPROVED", "user": {"login": "cy"}},
                {"official": false, "state": "REQUEST_CHANGES", "user": {"login": "di"}},
            ]),
            (HostKind::Forgejo, "/repos/team/show/pulls/5/reviews?limit=50&page=1") => json!([]),
            (HostKind::Forgejo, "/repos/team/show/commits/c0ffee/status?limit=50&page=1") => {
                json!({
                    "statuses": [
                        {"context": "test", "status": "failure", "target_url": "/team/show/actions/runs/12/jobs/0"},
                        {"context": "docs", "status": "skipped", "target_url": "/team/show/actions/runs/1/jobs/0"},
                    ],
                })
            }
            (HostKind::Forgejo, "/repos/team/show/actions/runs?head_sha=c0ffee&limit=50") => {
                json!({
                    "workflow_runs": [
                        {"id": 901, "html_url": "https://codeberg.org/team/show/actions/runs/1"},
                        {"id": 912, "html_url": "https://codeberg.org/team/show/actions/runs/12"},
                    ],
                })
            }
            _ if method == "POST" => {
                asked.lock().unwrap().push(path.to_owned());
                json!({})
            }
            _ => return (404, format!("{{\"message\": \"no {path}\"}}")),
        };
        (200, answer.to_string())
    })
}

#[test]
fn each_site_gives_the_lists_the_checks_and_the_right_run_to_start_again() {
    let branch = HeadBranch {
        repository: "team/show".to_owned(),
        name: "signs".to_owned(),
        commit: "c0ffee".to_owned(),
    };
    let numbers = |it: &Overview| {
        (
            it.branch,
            it.waiting.clone(),
            it.yours.clone(),
            it.open.clone(),
        )
    };
    for (kind, lists, checks, review, again) in [
        (
            HostKind::GitHub,
            (Some(8), vec![4], vec![], vec![5, 4]),
            CheckStatus::Running,
            ReviewState::Approvals {
                given: 1,
                needed: 2,
            },
            "/repos/team/show/actions/runs/7/rerun-failed-jobs",
        ),
        (
            HostKind::GitLab,
            (Some(4), vec![4], vec![], vec![4, 5]),
            CheckStatus::Failed,
            ReviewState::Approved,
            "\"gid://gitlab/Ci::Pipeline/3\"",
        ),
        (
            HostKind::Forgejo,
            (Some(5), vec![4], vec![5], vec![5, 4]),
            CheckStatus::Passed,
            ReviewState::Approved,
            "/repos/team/show/actions/runs/912/rerun",
        ),
    ] {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let server = site_with_pull_requests(kind, Arc::clone(&asked));
        let instance = HostInstance {
            host: "site.example".to_owned(),
            kind,
            api_url: server.base_url(),
            client_id: None,
        };
        let sign_ins = signed_in(
            &Arc::new(FakeCredentialStore::new()),
            &[("site.example", "token")],
        );
        let client = RestHostClient::new(instance, LoopbackTransport, sign_ins);
        let repo = parse_remote_url("https://site.example/team/show.git").unwrap();

        let mut overview = client.overview(&repo, Some(&branch), 2).unwrap();
        if client.instance().needs_completing() {
            client.complete(&repo, &mut overview, None).unwrap();
        }
        assert_eq!(numbers(&overview), lists, "{kind:?}");
        assert_eq!(overview.default_branch, "main");
        let row = overview.row(4).unwrap();
        assert_eq!(
            (row.checks, row.review),
            (Some(checks), Some(review)),
            "{kind:?}"
        );

        let checks = client.checks(&repo, "c0ffee", Some(4)).unwrap();
        assert!(
            !checks
                .iter()
                .any(|it| it.url.as_deref().is_some_and(|url| url.starts_with("file")))
        );
        client.run_failed_again(&repo, &checks).unwrap();
        assert_eq!(*asked.lock().unwrap(), [again], "{kind:?}");
    }
}

#[test]
fn replies_show_on_the_commits_that_pending_comments_were_written_for() {
    let kind = HostKind::GitHub;
    let server = site_with_a_discussion(kind, Arc::default());
    let site = site(&server, kind);
    let store = Arc::new(FakeCredentialStore::new());
    let sign_ins = signed_in(&store, &[(site.host.as_str(), "tok")]);
    let repo = parse_remote_url(&format!("https://{}/altqx/hikari", site.host)).unwrap();
    let client = RestHostClient::new(site, LoopbackTransport, sign_ins);
    let shown = client.discussion(&repo, 7).unwrap();

    let mut merged = shown.clone();
    merged.request.head_commit = "pushed".to_owned();
    merged.request.state = PullRequestState::Merged;
    let thread = &mut merged.threads[0];
    thread.line = Some(TextLine {
        old: Some(6),
        new: None,
    });
    thread.is_resolved = true;
    thread.comments.push(thread.comments[0].clone());
    let mut new = thread.clone();
    new.id = "new".to_owned();
    new.commit = Some("pushed".to_owned());
    merged.threads.push(new);

    assert!(merged.has_to_wait(&shown, true));
    assert!(!merged.has_to_wait(&shown, false));
    let told = merged.on_commits_of(&shown);
    assert_eq!(told.request.state, PullRequestState::Merged);
    assert_eq!(told.request.head_commit, shown.request.head_commit);
    assert_eq!(told.threads.len(), shown.threads.len());
    let (before, now) = (&shown.threads[0], &told.threads[0]);
    assert_eq!((now.line, now.is_resolved), (before.line, true));
    assert_eq!(now.comments.len(), before.comments.len() + 1);
}

fn site_with_a_discussion(
    kind: HostKind,
    sent: Arc<Mutex<Vec<(String, serde_json::Value)>>>,
) -> FakeHttpServer {
    let made_at = "2026-03-01T00:00:00Z";
    let made = AtomicUsize::new(0);
    let list = |nodes: serde_json::Value| json!({"pageInfo": {}, "nodes": nodes});
    let github_thread = |line: serde_json::Value, side: &str| {
        json!({"id": "T", "isResolved": false, "isOutdated": line.is_null(), "path": "01.ass",
            "line": line, "originalLine": 9, "diffSide": side, "subjectType": "LINE",
            "viewerCanResolve": true, "viewerCanUnresolve": false,
            "comments": {"nodes": [{"author": {"login": "ana"}, "body": "Too fast",
                "createdAt": made_at, "originalCommit": {"oid": "old"}}]}})
    };
    let github = json!({"data": {"repository": {
        "viewerPermission": "WRITE", "mergeCommitAllowed": false, "squashMergeAllowed": true,
        "pullRequest": {"number": 7, "title": "Signs", "state": "OPEN", "headRefOid": "head",
            "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED",
            "reviewDecision": "CHANGES_REQUESTED",
            "comments": list(json!([{"body": "Hi", "createdAt": made_at}])),
            "reviews": list(json!([{"state": "PENDING"}, {"state": "CHANGES_REQUESTED",
                "submittedAt": "2026-02-01T00:00:00Z"}])),
            "reviewThreads": list(json!([github_thread(json!(3), "LEFT"),
                github_thread(json!(null), "RIGHT")]))}}}});
    let note = |head: &str| {
        json!({"notes": {"nodes": [{"author": {"username": "ana"}, "body": "Too fast",
            "createdAt": made_at, "position": {"newPath": "01.ass", "oldPath": "01.ass",
                "oldLine": if head == "head" { json!(3) } else { json!(null) },
                "newLine": if head == "head" { json!(null) } else { json!(9) },
                "diffRefs": {"headSha": head}}}]},
            "id": "gid://gitlab/Discussion/T", "resolvable": true, "resolved": false,
            "userPermissions": {"resolveNote": true}})
    };
    let words = |body: &str, is_system: bool, at: &str| json!({"notes": {"nodes": [{"body": body, "system": is_system, "createdAt": at}]}});
    let gitlab = json!({"data": {"project": {"squashReadOnly": true, "mergeRequest": {
        "iid": "7", "title": "Signs", "state": "opened", "squash": true,
        "detailedMergeStatus": "REQUESTED_CHANGES", "userPermissions": {"canMerge": true},
        "diffHeadSha": "head",
        "diffRefs": {"baseSha": "base", "startSha": "start", "headSha": "head"},
        "discussions": list(json!([note("head"), note("old"), words("Hi", false, made_at),
            words("requested changes", true, "2026-02-01T00:00:00Z")]))}}}});
    FakeHttpServer::start(move |method, path, _, body| {
        let path = path.split('?').next().unwrap();
        let place = |id: u64, new: u64, old: u64| {
            json!({"id": id, "path": "01.ass", "position": new, "original_position": old,
                "body": "Too fast", "created_at": made_at, "pull_request_review_id": 5,
                "user": {"login": "ana"}})
        };
        let answer = match (kind, method, path.rsplit('/').next().unwrap()) {
            (HostKind::GitHub, "POST", "graphql") => github.clone(),
            (HostKind::GitLab, "POST", "graphql") => gitlab.clone(),
            (HostKind::Forgejo, "GET", "hikari") => {
                json!({"allow_squash_merge": true, "permissions": {"push": true}})
            }
            (HostKind::Forgejo, "GET", "7") => {
                json!({"number": 7, "title": "WIP: Signs", "state": "open", "draft": false,
                    "mergeable": true, "head": {"sha": "head"}, "base": {"sha": "base"}})
            }
            (HostKind::Forgejo, "GET", "comments") if path.contains("/reviews/") => {
                let mut moved = place(2, 9, 0);
                moved["diff_hunk"] = json!("@@ -8,1 +8,2 @@\n one\n+two");
                json!([place(1, 0, 3), moved, place(3, 0, 3)])
            }
            (HostKind::Forgejo, "GET", "01.ass") => {
                assert!(path.ends_with("/hikari/raw/01.ass"));
                return (200, "another\n".repeat(9));
            }
            (HostKind::Forgejo, "GET", "comments") => {
                json!([{"body": "Hi", "created_at": made_at}])
            }
            (HostKind::Forgejo, "GET", "reviews") => {
                json!([{"id": 5, "state": "REQUEST_CHANGES", "comments_count": 3,
                    "submitted_at": "2026-02-01T00:00:00Z", "user": {"login": "ana"}}])
            }
            (HostKind::Forgejo, "GET", "commits") => json!([]),
            (_, "GET", _) => json!({}),
            _ => {
                let body = serde_json::from_slice(body).unwrap_or(json!(null));
                let end = path.split("hikari/").last().unwrap();
                let end = end.rsplit("merge_requests/7/").next().unwrap();
                sent.lock().unwrap().push((format!("{method} {end}"), body));
                let made = made.fetch_add(1, Ordering::Relaxed) + 1;
                json!({ "id": made })
            }
        };
        (200, answer.to_string())
    })
}

#[test]
fn a_review_reaches_each_site_in_one_piece_and_a_merge_names_the_commit_that_was_read() {
    let line = |old, new| Some(TextLine { old, new });
    let gitlab_note = |old: serde_json::Value, new: serde_json::Value| {
        json!({"note": "Slower", "position": {"position_type": "text", "base_sha": "base",
            "start_sha": "start", "head_sha": "head", "old_path": "01.ass", "new_path": "01.ass",
            "old_line": old, "new_line": new}})
    };
    let expected = [
        (
            HostKind::GitHub,
            vec![
                (
                    "POST pulls/7/reviews",
                    json!({"commit_id": "head", "event": "APPROVE", "body": "Nice",
                    "comments": [
                        {"path": "01.ass", "side": "RIGHT", "line": 5, "body": "Slower"},
                        {"path": "01.ass", "side": "LEFT", "line": 6, "body": "Slower"}]}),
                ),
                (
                    "PUT pulls/7/merge",
                    json!({"merge_method": "squash", "sha": "head"}),
                ),
            ],
        ),
        (
            HostKind::GitLab,
            vec![
                ("POST draft_notes", gitlab_note(json!(4), json!(5))),
                ("POST draft_notes", gitlab_note(json!(6), json!(null))),
                ("POST draft_notes", json!({"note": "Nice"})),
                ("POST approve", json!({"sha": "head"})),
                ("PUT draft_notes/1/publish", json!(null)),
                ("PUT draft_notes/2/publish", json!(null)),
                ("PUT draft_notes/3/publish", json!(null)),
                ("PUT merge", json!({"squash": true, "sha": "head"})),
            ],
        ),
        (
            HostKind::Forgejo,
            vec![
                (
                    "POST pulls/7/reviews",
                    json!({"commit_id": "head", "event": "APPROVED", "body": "Nice",
                    "comments": [
                        {"path": "01.ass", "new_position": 5, "old_position": 0, "body": "Slower"},
                        {"path": "01.ass", "new_position": 0, "old_position": 6, "body": "Slower"}]}),
                ),
                (
                    "POST pulls/7/merge",
                    json!({"Do": "squash", "head_commit_id": "head"}),
                ),
            ],
        ),
    ];
    for (kind, requests) in expected {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let server = site_with_a_discussion(kind, Arc::clone(&sent));
        let site = site(&server, kind);
        let sign_ins = signed_in(
            &Arc::new(FakeCredentialStore::new()),
            &[(site.host.as_str(), "tok")],
        );
        let repo = parse_remote_url(&format!("https://{}/altqx/hikari", site.host)).unwrap();
        let client = RestHostClient::new(site, LoopbackTransport, sign_ins);

        let about = client.discussion(&repo, 7).unwrap();
        let lines: Vec<_> = about.threads.iter().map(|thread| thread.line).collect();
        assert_eq!(
            lines,
            [line(Some(3), None), line(None, Some(9))],
            "{kind:?}"
        );
        assert_eq!(about.methods, [MergeMethod::Squash], "{kind:?}");
        assert!(
            matches!(
                about.events[0].kind,
                EventKind::Review {
                    verdict: Verdict::ChangesRequested,
                    ..
                }
            ) && about.events[1].kind == EventKind::Comment("Hi".to_owned())
                && about.events.len() == 2,
            "{kind:?}: {:?}",
            about.events
        );
        if kind == HostKind::Forgejo {
            assert_eq!(about.threads[0].comments.len(), 2);
            let outdated = about.threads.iter().map(|thread| thread.is_outdated);
            assert_eq!(outdated.collect::<Vec<_>>(), [false, true]);
        } else {
            assert_eq!(about.blocked, Some(Blocked::ChangesRequested), "{kind:?}");
            assert_eq!(about.threads[0].commit, None, "{kind:?}");
            assert_eq!(about.threads[1].commit.as_deref(), Some("old"), "{kind:?}");
        }

        let comment = |line: Option<TextLine>| LineComment {
            path: "01.ass".to_owned(),
            old_path: None,
            line: line.unwrap(),
            body: "Slower".to_owned(),
        };
        let review = NewReview {
            event: ReviewEvent::Approve,
            body: "Nice".to_owned(),
            comments: vec![
                comment(line(Some(4), Some(5))),
                comment(line(Some(6), None)),
            ],
        };
        assert_eq!(client.submit_review(&repo, &about, &review), Ok(None));
        client.merge(&repo, &about, MergeMethod::Squash).unwrap();
        let requests: Vec<_> = requests
            .into_iter()
            .map(|(request, body)| (request.to_owned(), body))
            .collect();
        assert_eq!(*sent.lock().unwrap(), requests, "{kind:?}");
    }
}

#[test]
fn a_gitlab_review_that_fails_midway_leaves_no_drafts_and_says_what_went_out() {
    for (refused, unsent, dropped) in [
        ("POST approve", None, vec!["1", "2"]),
        ("PUT draft_notes/2/publish", Some(1), vec!["2"]),
    ] {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let site_with_discussion = {
            let sent = Arc::clone(&sent);
            let made = AtomicUsize::new(0);
            FakeHttpServer::start(move |method, path, _, _| {
                let end = path.rsplit("merge_requests/7/").next().unwrap();
                let request = format!("{method} {end}");
                if path == "/graphql" {
                    let about = json!({"iid": "7", "state": "opened", "diffHeadSha": "head"});
                    let answer = json!({"data": {"project": {"mergeRequest": about}}});
                    return (200, answer.to_string());
                }
                if request == refused {
                    return (409, "{}".to_owned());
                }
                if let Some(draft) = request.strip_prefix("DELETE draft_notes/") {
                    sent.lock().unwrap().push(draft.to_owned());
                }
                let made = made.fetch_add(1, Ordering::Relaxed) + 1;
                (200, json!({ "id": made }).to_string())
            })
        };
        let site = site(&site_with_discussion, HostKind::GitLab);
        let sign_ins = signed_in(
            &Arc::new(FakeCredentialStore::new()),
            &[(site.host.as_str(), "tok")],
        );
        let repo = parse_remote_url(&format!("https://{}/altqx/hikari", site.host)).unwrap();
        let client = RestHostClient::new(site, LoopbackTransport, sign_ins);
        let about = client.discussion(&repo, 7).unwrap();
        let line = TextLine {
            old: None,
            new: Some(5),
        };
        let review = NewReview {
            event: ReviewEvent::Approve,
            body: "Nice".to_owned(),
            comments: vec![LineComment {
                path: "01.ass".to_owned(),
                old_path: None,
                line,
                body: "Slower".to_owned(),
            }],
        };
        let answer = client.submit_review(&repo, &about, &review);
        let first = answer.ok().map(|left| left.unwrap().first);
        assert_eq!(first, unsent, "{refused}");
        assert_eq!(*sent.lock().unwrap(), dropped, "{refused}");
    }
}

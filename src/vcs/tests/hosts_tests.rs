use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hikari_seams::{CredentialStore, ServiceError};
use hikari_vcs::hosts::accounts::{
    DeviceCodeChallenge, DevicePollStatus, HOST_CREDENTIAL_SERVICE, build_pkce_request,
    exchange_pkce_code, pkce_s256_challenge, poll_device_code, probe_unknown_host, read_host_token,
    sign_in_with_token, sign_out_host, start_device_code,
};
use hikari_vcs::hosts::api::{HostsApiCaller, HostsApiContext, handle_hosts_operation};
use hikari_vcs::hosts::client::RestHostClient;
use hikari_vcs::hosts::{
    CheckStatus, CreatePullRequest, GitHostClient, HostInstance, HostKind, HttpRequest,
    HttpResponse, HttpTransport, MergeMethod, NewComment, PullRequestState, RemoteRepoRef,
    ReviewEvent, SignInMethod, parse_remote_url,
};
use hikari_vcs::{VcsFailure, VcsProblem};
use serde_json::json;

struct FakeCredentialStore {
    map: Mutex<HashMap<(String, String), String>>,
}

impl FakeCredentialStore {
    fn new() -> Self {
        Self {
            map: Mutex::new(HashMap::new()),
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
    let DevicePollStatus::Authorized {
        access_token,
        scopes,
    } = poll_device_code(
        &transport,
        &format!("{}/login/oauth/access_token", server.base_url()),
        "cid",
        &challenge.device_code,
    )
    .unwrap()
    else {
        panic!("expected authorized");
    };
    assert_eq!(access_token, "gho_secret_tok");

    let (pkce_tok, _) = exchange_pkce_code(
        &transport,
        &format!("{}/oauth/pkce/token", server.base_url()),
        "cid",
        "http://127.0.0.1/cb",
        "code-1",
        "ver-1",
    )
    .unwrap();
    assert_eq!(pkce_tok, "fj_pkce_tok");

    let creds = FakeCredentialStore::new();
    let instance = HostInstance {
        host: "github.example".to_owned(),
        kind: HostKind::GitHub,
        api_url: server.base_url(),
        client_id: None,
    };
    let account = sign_in_with_token(
        &transport,
        &creds,
        &instance,
        &access_token,
        SignInMethod::DeviceCode,
        scopes,
    )
    .unwrap();
    assert_eq!(account.username, "ana");
    let serialized = serde_json::to_string(&account).unwrap();
    assert!(!serialized.contains("gho_secret_tok"));
    assert_eq!(
        read_host_token(&creds, "github.example")
            .unwrap()
            .as_deref(),
        Some("gho_secret_tok")
    );
    assert_eq!(
        creds
            .read(HOST_CREDENTIAL_SERVICE, "github.example")
            .unwrap()
            .as_deref(),
        Some("gho_secret_tok")
    );
    assert!(sign_out_host(&creds, "github.example").unwrap());
    assert_eq!(read_host_token(&creds, "github.example").unwrap(), None);
}

#[test]
fn github_gitlab_forgejo_clients_and_hosts_api_work_without_leaking_tokens() {
    let server = FakeHttpServer::start(|method, path, headers, _| {
        let auth = headers
            .iter()
            .find(|(k, _)| {
                k.eq_ignore_ascii_case("authorization") || k.eq_ignore_ascii_case("private-token")
            })
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        match (method, path) {
            ("GET", "/gh/repos/altqx/hikari/pulls?state=open") if auth == "Bearer gh-tok" => (
                200,
                json!([{
                    "number": 42,
                    "title": "Fix timing",
                    "body": "Details",
                    "state": "open",
                    "draft": false,
                    "user": {"login": "alex"},
                    "head": {"ref": "feature/signs", "sha": "abc123"},
                    "base": {"ref": "main"},
                    "html_url": "https://github.com/altqx/hikari/pull/42",
                    "mergeable": true,
                    "mergeable_state": "clean",
                    "requested_reviewers": [{"login": "ana"}]
                }])
                .to_string(),
            ),
            ("GET", "/gh/repos/altqx/hikari/pulls/42") => (
                200,
                json!({
                    "number": 42,
                    "title": "Fix timing",
                    "body": "Details",
                    "state": "open",
                    "user": {"login": "alex"},
                    "head": {"ref": "feature/signs", "sha": "abc123"},
                    "base": {"ref": "main"},
                    "html_url": "https://github.com/altqx/hikari/pull/42",
                    "mergeable": true,
                    "mergeable_state": "clean"
                })
                .to_string(),
            ),
            ("GET", "/gh/repos/altqx/hikari/pulls/42/comments") => (
                200,
                json!([{
                    "id": 900,
                    "user": {"login": "ana"},
                    "body": "Fade in here",
                    "path": "ep01.ass",
                    "line": 12,
                    "commit_id": "abc123",
                    "position": 4
                }])
                .to_string(),
            ),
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
            ("POST", "/gh/repos/altqx/hikari/pulls/42/comments") => (
                201,
                json!({"id": 901, "user": {"login": "ana"}, "body": "LGTM", "path": "ep01.ass", "line": 12})
                    .to_string(),
            ),
            ("POST", "/gh/repos/altqx/hikari/pulls/42/reviews") => (200, "{}".to_owned()),
            ("POST", "/gh/graphql") => (200, r#"{"data":{}}"#.to_owned()),
            ("PUT", "/gh/repos/altqx/hikari/pulls/42/merge") => (200, r#"{"merged":true}"#.to_owned()),
            ("GET", "/gh/repos/altqx/hikari/commits/abc123/check-runs") => (
                200,
                json!({
                    "check_runs": [
                        {"id": 77, "name": "CI", "status": "completed", "conclusion": "failure", "html_url": "https://ci/77"}
                    ]
                })
                .to_string(),
            ),
            ("POST", "/gh/repos/altqx/hikari/actions/runs/77/rerun-failed-jobs") => {
                (201, "{}".to_owned())
            }
            ("GET", "/gl/projects/team%2Fshow/merge_requests?state=opened")
                if auth == "gl-tok" =>
            {
                (
                    200,
                    json!([{
                        "iid": 7,
                        "title": "Episode 2",
                        "description": "",
                        "state": "opened",
                        "draft": false,
                        "author": {"username": "bo"},
                        "source_branch": "ep02",
                        "sha": "111",
                        "target_branch": "main",
                        "web_url": "https://gitlab.example/team/show/-/merge_requests/7",
                        "detailed_merge_status": "mergeable"
                    }])
                    .to_string(),
                )
            }
            ("GET", "/fj/repos/team/show/pulls?state=open") if auth == "token fj-tok" => (
                200,
                json!([{
                    "number": 9,
                    "title": "Typesetting",
                    "body": "",
                    "state": "open",
                    "merged": false,
                    "user": {"login": "cat"},
                    "head": {"ref": "ts", "sha": "222"},
                    "base": {"ref": "main"},
                    "html_url": "https://codeberg.org/team/show/pulls/9",
                    "mergeable": true
                }])
                .to_string(),
            ),
            _ => (404, format!(r#"{{"missing":"{method} {path}"}}"#)),
        }
    });

    let creds = Arc::new(FakeCredentialStore::new());
    creds
        .write(HOST_CREDENTIAL_SERVICE, "github.com", "gh-tok")
        .unwrap();
    creds
        .write(HOST_CREDENTIAL_SERVICE, "gitlab.example", "gl-tok")
        .unwrap();
    creds
        .write(HOST_CREDENTIAL_SERVICE, "codeberg.org", "fj-tok")
        .unwrap();

    let gh = RestHostClient::new(
        HostInstance {
            host: "github.com".to_owned(),
            kind: HostKind::GitHub,
            api_url: format!("{}/gh", server.base_url()),
            client_id: None,
        },
        LoopbackTransport,
        creds.clone(),
    );
    let repo = parse_remote_url("https://github.com/altqx/hikari.git").unwrap();
    let prs = gh.list_pull_requests(&repo).unwrap();
    assert_eq!(prs.len(), 1);
    assert_eq!(prs[0].number, 42);
    assert!(prs[0].review_requested);

    let (pr, threads) = gh.get_pull_request(&repo, 42).unwrap();
    assert_eq!(pr.state, PullRequestState::Open);
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].line, Some(12));

    let created = gh
        .create_pull_request(
            &repo,
            &CreatePullRequest {
                title: "New PR".to_owned(),
                body: "".to_owned(),
                head_branch: "feat".to_owned(),
                base_branch: "main".to_owned(),
                draft: true,
            },
        )
        .unwrap();
    assert_eq!(created.state, PullRequestState::Draft);

    let c = gh
        .add_comment(
            &repo,
            42,
            &NewComment {
                body: "LGTM".to_owned(),
                path: Some("ep01.ass".to_owned()),
                line: Some(12),
                commit_id: Some("abc123".to_owned()),
                reply_to: None,
            },
        )
        .unwrap();
    assert_eq!(c.id, "901");
    gh.submit_review(&repo, 42, ReviewEvent::Approve, "Ship it")
        .unwrap();
    gh.set_thread_resolved(&repo, 42, "PRRT_1", true).unwrap();
    gh.merge_pull_request(&repo, 42, MergeMethod::Squash, Some("Fix timing (#42)"))
        .unwrap();
    let checks = gh.list_checks(&repo, "abc123").unwrap();
    assert_eq!(checks[0].status, CheckStatus::Failed);
    assert!(checks[0].can_rerun);
    gh.rerun_failed_check(&repo, "77").unwrap();

    let gl = RestHostClient::new(
        HostInstance {
            host: "gitlab.example".to_owned(),
            kind: HostKind::GitLab,
            api_url: format!("{}/gl", server.base_url()),
            client_id: None,
        },
        LoopbackTransport,
        creds.clone(),
    );
    let gl_repo = parse_remote_url("https://gitlab.example/team/show.git").unwrap();
    assert_eq!(gl.list_pull_requests(&gl_repo).unwrap()[0].number, 7);

    let fj = RestHostClient::new(
        HostInstance {
            host: "codeberg.org".to_owned(),
            kind: HostKind::Forgejo,
            api_url: format!("{}/fj", server.base_url()),
            client_id: None,
        },
        LoopbackTransport,
        creds.clone(),
    );
    let fj_repo = parse_remote_url("https://codeberg.org/team/show.git").unwrap();
    assert_eq!(fj.list_pull_requests(&fj_repo).unwrap()[0].number, 9);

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
    let creds = Arc::new(FakeCredentialStore::new());
    creds
        .write(HOST_CREDENTIAL_SERVICE, "github.com", "gh-secret")
        .unwrap();
    creds
        .write(HOST_CREDENTIAL_SERVICE, "gitlab.example", "gl-secret")
        .unwrap();

    let gh = RestHostClient::new(
        HostInstance::github_com(),
        CountingRejectTransport {
            calls: Arc::clone(&calls),
        },
        creds.clone(),
    );
    let valid_repo = parse_remote_url("https://github.com/altqx/hikari.git").unwrap();

    let cross_host = parse_remote_url("https://evil.example/altqx/hikari.git").unwrap();
    assert!(gh.list_pull_requests(&cross_host).is_err());
    assert!(
        gh.set_thread_resolved(&cross_host, 1, "PRRT_1", true)
            .is_err()
    );

    let bad_owner = RemoteRepoRef {
        host: "github.com".to_owned(),
        owner: "../admin".to_owned(),
        repo: "hikari".to_owned(),
        full_path: "../admin/hikari".to_owned(),
    };
    assert!(gh.list_pull_requests(&bad_owner).is_err());

    let bad_repo = RemoteRepoRef {
        host: "github.com".to_owned(),
        owner: "altqx".to_owned(),
        repo: "hikari?state=all#".to_owned(),
        full_path: "altqx/hikari?state=all#".to_owned(),
    };
    assert!(gh.list_pull_requests(&bad_repo).is_err());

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
        assert!(gh.list_checks(&valid_repo, payload).is_err());
        assert!(gh.rerun_failed_check(&valid_repo, payload).is_err());
        assert!(
            gh.set_thread_resolved(&valid_repo, 1, payload, true)
                .is_err()
        );
        assert!(
            gh.add_comment(
                &valid_repo,
                1,
                &NewComment {
                    body: "hi".to_owned(),
                    path: None,
                    line: None,
                    commit_id: None,
                    reply_to: Some(payload.to_owned()),
                },
            )
            .is_err()
        );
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
        creds,
    );
    let bad_gl = RemoteRepoRef {
        host: "gitlab.example".to_owned(),
        owner: "team/..".to_owned(),
        repo: "show".to_owned(),
        full_path: "team/../show".to_owned(),
    };
    assert!(gl.list_pull_requests(&bad_gl).is_err());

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
            &json!({"check_id": "../../../../user/keys#"})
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
    let creds = Arc::new(FakeCredentialStore::new());
    let gh = RestHostClient::new(
        HostInstance {
            host: "github.com".to_owned(),
            kind: HostKind::GitHub,
            api_url: server.base_url(),
            client_id: None,
        },
        LoopbackTransport,
        creds,
    );
    let repo = RemoteRepoRef {
        host: "github.com".to_owned(),
        owner: "team+one".to_owned(),
        repo: "sub%2e%2e".to_owned(),
        full_path: "team+one/sub%2e%2e".to_owned(),
    };
    let _ = gh.list_checks(&repo, "ref%2F1").unwrap();
    let paths = seen_paths.lock().unwrap();
    assert_eq!(
        paths.as_slice(),
        &["/repos/team%2Bone/sub%252e%252e/commits/ref%252F1/check-runs"]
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
    assert!(
        sign_in_with_token(
            &transport,
            creds.as_ref(),
            &http_instance,
            "secret-tok",
            SignInMethod::Token,
            vec!["repo".to_owned()],
        )
        .is_err()
    );
    assert_eq!(
        read_host_token(creds.as_ref(), "git.example.com").unwrap(),
        None
    );

    let client = RestHostClient::new(
        http_instance,
        CountingRejectTransport {
            calls: Arc::clone(&calls),
        },
        creds,
    );
    let repo = parse_remote_url("https://git.example.com/altqx/hikari.git").unwrap();
    assert!(client.list_pull_requests(&repo).is_err());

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
    let poll = DevicePollStatus::Authorized {
        access_token: "gho_super_secret_token_999".to_owned(),
        scopes: vec!["repo".to_owned()],
    };
    let poll_dbg = format!("{poll:?}");
    assert!(!poll_dbg.contains("gho_super_secret_token_999"));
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
    let creds = Arc::new(FakeCredentialStore::new());
    creds
        .write(HOST_CREDENTIAL_SERVICE, "github.com", token)
        .unwrap();
    let gh = RestHostClient::new(
        HostInstance {
            host: "github.com".to_owned(),
            kind: HostKind::GitHub,
            api_url: server.base_url(),
            client_id: None,
        },
        LoopbackTransport,
        creds,
    );
    let repo = parse_remote_url("https://github.com/altqx/hikari.git").unwrap();
    let err = gh.list_pull_requests(&repo).unwrap_err();
    assert!(!err.message.contains(token));
    assert!(!err.message.contains("gho_echoed"));
    assert!(err.message.contains("[redacted]"));
}

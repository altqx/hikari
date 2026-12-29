#![forbid(unsafe_code)]

pub mod auth;
pub mod client;
pub mod cloud_styles;
pub mod error;
pub mod github_clone;
pub mod state;
pub mod store;
pub mod sync;

pub use auth::{
    AuthCallback, DEFAULT_LOOPBACK_TIMEOUT, LoopbackAuthSession, PkceChallenge, constant_time_eq,
    s256_challenge,
};
pub use client::{
    AccountClient, AccountClientConfig, ConditionalGet, DEFAULT_ACCOUNTS_BASE_URL,
    DeleteTokenResponse, HttpResource, Precondition,
};
pub use error::{AccountError, normalize_etag, parse_error_response, quote_etag};
pub use state::{
    AccountProfile, AccountState, AccountStatus, AccountSummary, AvatarCache, SyncBadgeStatus,
};
pub use store::{
    ACCOUNT_CREDENTIAL_SERVICE, GITHUB_APP_CREDENTIAL_ACCOUNT, LocalAccountStore,
    SESSION_CREDENTIAL_ACCOUNT, SessionTokens,
};

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use hikari_seams::{CredentialStore, ServiceError};
    use serde_json::{Value, json};
    use url::Url;

    use super::*;

    #[derive(Default)]
    struct LocalKeyring {
        entries: Mutex<HashMap<(String, String), String>>,
    }

    impl CredentialStore for LocalKeyring {
        fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
            Ok(self
                .entries
                .lock()
                .unwrap()
                .get(&(service.to_owned(), account.to_owned()))
                .cloned())
        }

        fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), ServiceError> {
            self.entries
                .lock()
                .unwrap()
                .insert((service.to_owned(), account.to_owned()), secret.to_owned());
            Ok(())
        }

        fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
            Ok(self
                .entries
                .lock()
                .unwrap()
                .remove(&(service.to_owned(), account.to_owned()))
                .is_some())
        }
    }

    struct CapturedRequest {
        method: String,
        path: String,
        headers: HashMap<String, String>,
        body: Vec<u8>,
    }

    struct LoopbackServer {
        base_url: String,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl LoopbackServer {
        fn spawn(
            expected_requests: usize,
            handler: impl Fn(CapturedRequest) -> (u16, Vec<(&'static str, String)>, Vec<u8>)
            + Send
            + 'static,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let handle = thread::spawn(move || {
                for _ in 0..expected_requests {
                    let (mut stream, _) = listener.accept().unwrap();
                    let req = read_request(&mut stream);
                    let (status, resp_headers, body) = handler(req);
                    let mut out = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    for (k, v) in resp_headers {
                        out.push_str(&format!("{k}: {v}\r\n"));
                    }
                    out.push_str("\r\n");
                    stream.write_all(out.as_bytes()).unwrap();
                    stream.write_all(&body).unwrap();
                    stream.flush().unwrap();
                }
            });
            Self {
                base_url: format!("http://{addr}"),
                handle: Some(handle),
            }
        }

        fn finish(mut self) {
            if let Some(handle) = self.handle.take() {
                handle.join().unwrap();
            }
        }
    }

    fn read_request(stream: &mut TcpStream) -> CapturedRequest {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        let head_end = loop {
            let n = stream.read(&mut tmp).unwrap();
            assert!(n > 0);
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let mut parsed_headers = [httparse::EMPTY_HEADER; 32];
        let mut req = httparse::Request::new(&mut parsed_headers);
        assert!(matches!(
            req.parse(&buf[..head_end]).unwrap(),
            httparse::Status::Complete(_)
        ));
        let method = req.method.unwrap().to_owned();
        let path = req.path.unwrap().to_owned();
        let mut headers = HashMap::new();
        for h in req.headers.iter() {
            headers.insert(
                h.name.to_ascii_lowercase(),
                String::from_utf8_lossy(h.value).into_owned(),
            );
        }
        let content_len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = buf[head_end..].to_vec();
        while body.len() < content_len {
            let n = stream.read(&mut tmp).unwrap();
            assert!(n > 0);
            body.extend_from_slice(&tmp[..n]);
        }
        body.truncate(content_len);
        CapturedRequest {
            method,
            path,
            headers,
            body,
        }
    }

    fn send_loopback_http(port: u16, path_and_query: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!(
            "GET {path_and_query} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).unwrap();
        stream.flush().unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        resp
    }

    #[test]
    fn loopback_pkce_oauth_exchange_verifies_state_s256_and_closes_listener() {
        let server = LoopbackServer::spawn(1, |req| {
            assert_eq!(req.method, "POST");
            assert_eq!(req.path, "/v1/auth/exchange");
            let ua = req.headers.get("user-agent").unwrap();
            assert!(ua.starts_with("HikariSub/0.1.0 ("));
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            assert_eq!(body["code"], "code-single-use");
            let verifier = body["code_verifier"].as_str().unwrap();
            assert_eq!(verifier.len(), 43);
            assert!(body["redirect_port"].as_u64().unwrap() >= 1024);
            (
                200,
                vec![("Content-Type", "application/json".to_owned())],
                serde_json::to_vec(&json!({
                    "access_token": "hka_access_initial",
                    "refresh_token": "hkr_refresh_initial",
                    "expires_in": 3600,
                    "account": {
                        "id": "acc-1",
                        "github_login": "octocat",
                        "display_name": "The Octocat",
                        "avatar_url": "https://avatars.githubusercontent.com/u/1",
                        "created_at": 1766678400
                    }
                }))
                .unwrap(),
            )
        });

        let session = LoopbackAuthSession::bind_sign_in(&server.base_url).unwrap();
        let port = session.port();
        let auth_url = Url::parse(session.authorize_url()).unwrap();
        assert_eq!(auth_url.path(), "/v1/auth/start");
        let params: HashMap<String, String> = auth_url.query_pairs().into_owned().collect();
        assert_eq!(
            params.get("port").map(String::as_str),
            Some(port.to_string().as_str())
        );
        assert_eq!(
            params.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        assert_eq!(
            params.get("code_challenge").map(String::as_str),
            Some(s256_challenge(session.pkce().verifier()).as_str())
        );
        let expected_state = params.get("state").unwrap().clone();
        let expected_redirect = format!("{}/signed-in", server.base_url);

        let browser = thread::spawn(move || {
            let favicon = send_loopback_http(port, "/favicon.ico");
            assert!(favicon.starts_with("HTTP/1.1 404 "));
            send_loopback_http(
                port,
                &format!("/callback?code=code-single-use&state={expected_state}"),
            )
        });

        let callback = session.wait_for_callback(Duration::from_secs(5)).unwrap();
        let browser_resp = browser.join().unwrap();
        assert!(browser_resp.starts_with("HTTP/1.1 302 "));
        assert!(browser_resp.contains(&format!("Location: {expected_redirect}")));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());

        let store = Arc::new(LocalAccountStore::new(Arc::new(LocalKeyring::default())));
        let client = AccountClient::new(
            AccountClientConfig::with_base_url(&server.base_url, "0.1.0"),
            Arc::clone(&store),
        )
        .unwrap();
        let tokens = client.exchange_code(&callback).unwrap();
        assert_eq!(tokens.account.github_login, "octocat");
        assert_eq!(tokens.access_token(), "hka_access_initial");
        assert_eq!(
            store.load_session().unwrap().unwrap().refresh_token(),
            "hkr_refresh_initial"
        );
        server.finish();
    }

    #[test]
    fn cancelling_during_in_flight_exchange_stores_no_credentials() {
        let accept_callback = || {
            let session =
                LoopbackAuthSession::bind_sign_in("https://accounts.hikarisub.org").unwrap();
            let cancel = session.cancel_handle();
            let target = format!("/callback?code=code-1&state={}", session.pkce().state());
            let port = session.port();
            let browser = thread::spawn(move || send_loopback_http(port, &target));
            let callback = session.wait_for_callback(Duration::from_secs(5)).unwrap();
            browser.join().unwrap();
            (callback, cancel)
        };
        let (sign_in_callback, cancel_sign_in) = accept_callback();
        let (install_callback, cancel_install) = accept_callback();
        let account = json!({ "id": "acc-1", "github_login": "octocat", "created_at": 1 });
        let profile: AccountProfile = serde_json::from_value(account.clone()).unwrap();

        let server = LoopbackServer::spawn(2, move |req| {
            match req.path.as_str() {
                "/v1/auth/exchange" => cancel_sign_in.store(true, Ordering::SeqCst),
                github_clone::GITHUB_APP_EXCHANGE_PATH => {
                    cancel_install.store(true, Ordering::SeqCst);
                }
                other => panic!("unexpected request: {other}"),
            }
            let body = json!({
                "access_token": "access",
                "refresh_token": "refresh",
                "expires_in": 3600,
                "account": account
            });
            (200, vec![], serde_json::to_vec(&body).unwrap())
        });
        let store = Arc::new(LocalAccountStore::new(Arc::new(LocalKeyring::default())));
        let client = Arc::new(
            AccountClient::new(
                AccountClientConfig::with_base_url(&server.base_url, "0.1.0"),
                Arc::clone(&store),
            )
            .unwrap(),
        );

        assert_eq!(
            client.exchange_code(&sign_in_callback),
            Err(AccountError::Cancelled)
        );
        assert_eq!(store.load_session().unwrap(), None);

        store
            .save_session(&SessionTokens::new(
                "hka_live".to_owned(),
                "hkr_live".to_owned(),
                3600,
                profile,
            ))
            .unwrap();
        let clone_client = github_clone::GitHubCloneClient::new(client);
        assert!(matches!(
            clone_client.exchange_install_code(&install_callback),
            Err(AccountError::Cancelled)
        ));
        assert!(!clone_client.is_connected().unwrap());
        assert!(store.load_session().unwrap().is_some());
        server.finish();
    }

    #[test]
    fn loopback_rejects_mismatched_state_and_enforces_timeout() {
        assert!(matches!(
            LoopbackAuthSession::bind_sign_in("https://accounts.hikarisub.org\r\nX-Injected: 1"),
            Err(AccountError::InvalidConfig(_))
        ));

        let session = LoopbackAuthSession::bind_sign_in("https://accounts.hikarisub.org").unwrap();
        let port = session.port();
        let attacker = thread::spawn(move || {
            send_loopback_http(
                port,
                "/callback?error=access_denied&code=evil-code&state=wrong-state-value",
            )
        });
        let err = session
            .wait_for_callback(Duration::from_secs(5))
            .unwrap_err();
        assert_eq!(err, AccountError::StateMismatch);
        assert!(attacker.join().unwrap().starts_with("HTTP/1.1 400 "));

        let idle = LoopbackAuthSession::bind_sign_in("https://accounts.hikarisub.org").unwrap();
        assert_eq!(
            idle.wait_for_callback(Duration::from_millis(25))
                .unwrap_err(),
            AccountError::Timeout
        );
    }

    #[test]
    fn refresh_rotation_on_401_etag_preconditions_export_and_delete() {
        let step = Arc::new(Mutex::new(0usize));
        let step_ref = Arc::clone(&step);
        let server = LoopbackServer::spawn(8, move |req| {
            let mut n = step_ref.lock().unwrap();
            *n += 1;
            match (*n, req.method.as_str(), req.path.as_str()) {
                (1, "GET", "/v1/me") => {
                    assert_eq!(
                        req.headers.get("authorization").map(String::as_str),
                        Some("Bearer hka_old")
                    );
                    (
                        401,
                        vec![],
                        serde_json::to_vec(&json!({
                            "error": { "code": "unauthorized", "message": "expired" }
                        }))
                        .unwrap(),
                    )
                }
                (2, "POST", "/v1/auth/refresh") => {
                    let body: Value = serde_json::from_slice(&req.body).unwrap();
                    assert_eq!(body["refresh_token"], "hkr_old");
                    (
                        200,
                        vec![],
                        serde_json::to_vec(&json!({
                            "access_token": "hka_rotated",
                            "refresh_token": "hkr_rotated",
                            "expires_in": 3600
                        }))
                        .unwrap(),
                    )
                }
                (3, "GET", "/v1/me") => {
                    assert_eq!(
                        req.headers.get("authorization").map(String::as_str),
                        Some("Bearer hka_rotated")
                    );
                    (
                        200,
                        vec![],
                        serde_json::to_vec(&json!({
                            "account": {
                                "id": "acc-1",
                                "github_login": "octocat",
                                "display_name": "The Octocat",
                                "created_at": 1766678400
                            },
                            "sync_epoch": "epoch-1",
                            "cloud_style_count": 3,
                            "cloud_style_limit": 100,
                            "storage_bytes": 1024,
                            "storage_limit_bytes": 26214400
                        }))
                        .unwrap(),
                    )
                }
                (4, "GET", "/v1/sync/manifest") => {
                    assert_eq!(
                        req.headers.get("if-none-match").map(String::as_str),
                        Some("\"etag-1\"")
                    );
                    (304, vec![], Vec::new())
                }
                (5, "PUT", "/v1/sync/resources/settings") => {
                    assert_eq!(
                        req.headers.get("if-match").map(String::as_str),
                        Some("\"stale-etag\"")
                    );
                    (
                        412,
                        vec![("ETag", "\"fresh-etag\"".to_owned())],
                        serde_json::to_vec(&json!({
                            "error": {
                                "code": "precondition_failed",
                                "message": "changed elsewhere",
                                "current_etag": "fresh-etag"
                            }
                        }))
                        .unwrap(),
                    )
                }
                (6, "GET", "/v1/account/export") => (
                    200,
                    vec![("Content-Type", "application/json".to_owned())],
                    br#"{"exported_at":1766678400,"cloud_styles":[]}"#.to_vec(),
                ),
                (7, "POST", "/v1/account/delete-token") => (
                    200,
                    vec![],
                    serde_json::to_vec(&json!({
                        "delete_token": "del-tok-123",
                        "confirm_handle": "octocat",
                        "expires_in": 600
                    }))
                    .unwrap(),
                ),
                (8, "DELETE", "/v1/account") => {
                    let body: Value = serde_json::from_slice(&req.body).unwrap();
                    assert_eq!(body["delete_token"], "del-tok-123");
                    assert_eq!(body["confirm_handle"], "octocat");
                    (204, vec![], Vec::new())
                }
                other => panic!("unexpected request: {other:?}"),
            }
        });

        let store = Arc::new(LocalAccountStore::new(Arc::new(LocalKeyring::default())));
        let profile = AccountProfile {
            id: "acc-1".to_owned(),
            github_login: "octocat".to_owned(),
            display_name: Some("The Octocat".to_owned()),
            avatar_url: None,
            created_at: 1766678400,
        };
        store
            .save_session(&SessionTokens::new(
                "hka_old".to_owned(),
                "hkr_old".to_owned(),
                3600,
                profile,
            ))
            .unwrap();

        let client = AccountClient::new(
            AccountClientConfig::with_base_url(&server.base_url, "0.1.0"),
            Arc::clone(&store),
        )
        .unwrap();

        let summary = client.fetch_me().unwrap();
        assert_eq!(summary.cloud_style_count, 3);
        let stored = store.load_session().unwrap().unwrap();
        assert_eq!(stored.access_token(), "hka_rotated");
        assert_eq!(stored.refresh_token(), "hkr_rotated");

        assert_eq!(
            client
                .get_with_etag("/v1/sync/manifest", Some("etag-1"))
                .unwrap(),
            ConditionalGet::NotModified
        );
        assert_eq!(
            client
                .put_with_if_match(
                    "/v1/sync/resources/settings",
                    Precondition::IfMatch("stale-etag"),
                    b"{}"
                )
                .unwrap_err(),
            AccountError::PreconditionFailed {
                current_etag: Some("fresh-etag".to_owned()),
                message: "changed elsewhere".to_owned(),
            }
        );

        let exported = client.export_account_data().unwrap();
        assert!(
            String::from_utf8(exported)
                .unwrap()
                .contains("cloud_styles")
        );

        let del = client.request_delete_token().unwrap();
        assert_eq!(del.confirm_handle, "octocat");
        let del_dbg = format!("{del:?}");
        assert!(!del_dbg.contains("del-tok-123"));
        assert!(del_dbg.contains("[redacted]"));
        client
            .delete_account(&del.delete_token, &del.confirm_handle)
            .unwrap();
        assert_eq!(store.load_session().unwrap(), None);

        server.finish();
    }

    #[test]
    fn sign_out_during_in_flight_refresh_never_resurrects_session() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (refresh_entered_tx, refresh_entered_rx) = std::sync::mpsc::channel::<()>();
        let (release_refresh_tx, release_refresh_rx) = std::sync::mpsc::channel::<()>();

        let server = thread::spawn(move || {
            let (mut refresh_stream, _) = listener.accept().unwrap();
            let req = read_request(&mut refresh_stream);
            assert_eq!(req.path, "/v1/auth/refresh");
            refresh_entered_tx.send(()).unwrap();

            let (mut signout_stream, _) = listener.accept().unwrap();
            let signout_req = read_request(&mut signout_stream);
            assert_eq!(signout_req.path, "/v1/auth/sign-out");
            let signout_resp =
                "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            signout_stream.write_all(signout_resp.as_bytes()).unwrap();
            signout_stream.flush().unwrap();

            release_refresh_rx.recv().unwrap();
            let body = serde_json::to_vec(&json!({
                "access_token": "hka_resurrected",
                "refresh_token": "hkr_resurrected",
                "expires_in": 3600
            }))
            .unwrap();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            refresh_stream.write_all(head.as_bytes()).unwrap();
            refresh_stream.write_all(&body).unwrap();
            refresh_stream.flush().unwrap();
        });

        let store = Arc::new(LocalAccountStore::new(Arc::new(LocalKeyring::default())));
        let profile = AccountProfile {
            id: "acc-race".to_owned(),
            github_login: "octocat".to_owned(),
            display_name: None,
            avatar_url: None,
            created_at: 1,
        };
        store
            .save_session(&SessionTokens::new(
                "hka_live".to_owned(),
                "hkr_live".to_owned(),
                3600,
                profile,
            ))
            .unwrap();

        let client = Arc::new(
            AccountClient::new(
                AccountClientConfig::with_base_url(format!("http://{addr}"), "0.1.0"),
                Arc::clone(&store),
            )
            .unwrap(),
        );

        let refresh_client = Arc::clone(&client);
        let refresh_handle = thread::spawn(move || refresh_client.refresh_session());
        refresh_entered_rx.recv().unwrap();

        let signout_client = Arc::clone(&client);
        let signout_handle = thread::spawn(move || signout_client.sign_out());
        release_refresh_tx.send(()).unwrap();

        assert_eq!(
            refresh_handle.join().unwrap(),
            Err(AccountError::Unauthorized)
        );
        signout_handle.join().unwrap().unwrap();
        assert_eq!(store.load_session().unwrap(), None);
        server.join().unwrap();
    }

    #[test]
    fn slow_sign_out_keeps_a_session_signed_in_meanwhile() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (sign_out_entered_tx, sign_out_entered_rx) = std::sync::mpsc::channel::<()>();
        let (release_sign_out_tx, release_sign_out_rx) = std::sync::mpsc::channel::<()>();
        let account = json!({ "id": "acc-1", "github_login": "octocat", "created_at": 1 });
        let profile: AccountProfile = serde_json::from_value(account.clone()).unwrap();

        let server = thread::spawn(move || {
            let (mut sign_out_stream, _) = listener.accept().unwrap();
            let sign_out = read_request(&mut sign_out_stream);
            assert_eq!(sign_out.path, "/v1/auth/sign-out");
            assert_eq!(
                sign_out.headers.get("authorization").map(String::as_str),
                Some("Bearer hka_old")
            );
            sign_out_entered_tx.send(()).unwrap();

            let (mut exchange_stream, _) = listener.accept().unwrap();
            assert_eq!(read_request(&mut exchange_stream).path, "/v1/auth/exchange");
            let body = serde_json::to_vec(&json!({
                "access_token": "hka_new",
                "refresh_token": "hkr_new",
                "expires_in": 3600,
                "account": account
            }))
            .unwrap();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            exchange_stream.write_all(head.as_bytes()).unwrap();
            exchange_stream.write_all(&body).unwrap();
            exchange_stream.flush().unwrap();

            release_sign_out_rx.recv().unwrap();
            sign_out_stream
                .write_all(
                    b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
            sign_out_stream.flush().unwrap();
        });

        let store = Arc::new(LocalAccountStore::new(Arc::new(LocalKeyring::default())));
        store
            .save_session(&SessionTokens::new(
                "hka_old".to_owned(),
                "hkr_old".to_owned(),
                3600,
                profile,
            ))
            .unwrap();
        store
            .write_secret(GITHUB_APP_CREDENTIAL_ACCOUNT, "old-grant")
            .unwrap();
        let client = Arc::new(
            AccountClient::new(
                AccountClientConfig::with_base_url(format!("http://{addr}"), "0.1.0"),
                Arc::clone(&store),
            )
            .unwrap(),
        );

        let sign_out_client = Arc::clone(&client);
        let sign_out = thread::spawn(move || sign_out_client.sign_out());
        sign_out_entered_rx.recv().unwrap();
        client
            .exchange_code(&AuthCallback::new("code".to_owned(), "v".repeat(43), 50000))
            .unwrap();
        release_sign_out_tx.send(()).unwrap();
        sign_out.join().unwrap().unwrap();

        assert_eq!(
            store.load_session().unwrap().unwrap().access_token(),
            "hka_new"
        );
        assert_eq!(
            store.read_secret(GITHUB_APP_CREDENTIAL_ACCOUNT).unwrap(),
            None
        );
        server.join().unwrap();
    }

    #[test]
    fn tokens_and_pkce_secrets_are_redacted_in_debug_and_signout_clears_cache() {
        let pkce = PkceChallenge::generate().unwrap();
        let pkce_dbg = format!("{pkce:?}");
        assert!(!pkce_dbg.contains(pkce.verifier()));
        assert!(!pkce_dbg.contains(pkce.state()));
        assert!(pkce_dbg.contains("[redacted]"));

        let callback = AuthCallback::new(
            "secret-auth-code-99".to_owned(),
            "secret-pkce-verifier-99".to_owned(),
            44444,
        );
        let cb_dbg = format!("{callback:?}");
        assert!(!cb_dbg.contains("secret-auth-code-99"));
        assert!(!cb_dbg.contains("secret-pkce-verifier-99"));

        let profile = AccountProfile {
            id: "acc-2".to_owned(),
            github_login: "hikari-user".to_owned(),
            display_name: Some("Hikari User".to_owned()),
            avatar_url: None,
            created_at: 1,
        };
        assert_eq!(profile.initials(), "HU");
        let tokens = SessionTokens::new(
            "hka_super_secret_token".to_owned(),
            "hkr_super_secret_refresh".to_owned(),
            3600,
            profile.clone(),
        );
        let tok_dbg = format!("{tokens:?}");
        assert!(!tok_dbg.contains("hka_super_secret_token"));
        assert!(!tok_dbg.contains("hkr_super_secret_refresh"));
        assert!(tok_dbg.contains("[redacted]"));

        let cache_root =
            std::env::temp_dir().join(format!("hikari-accounts-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache_root);
        let mut state = AccountState::new(Some(cache_root.clone()));
        state.complete_sign_in(profile);
        state.set_avatar_bytes(b"png-bytes".to_vec());
        assert!(state.avatar_cache().avatar_path().unwrap().is_file());
        state.sign_out_cleanup();
        assert_eq!(state.status(), &AccountStatus::SignedOut);
        assert!(state.avatar_bytes().is_none());
        assert!(!state.avatar_cache().avatar_path().unwrap().exists());
        let _ = std::fs::remove_dir_all(&cache_root);
    }
}

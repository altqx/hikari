use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use url::Url;

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::accounts::{
    DevicePollStatus, PkceRequest, TokenGrant, build_pkce_request, exchange_pkce_code,
    poll_device_code, start_device_code,
};
use crate::hosts::{HostInstance, HttpTransport};

const LOOK_AGAIN: Duration = Duration::from_millis(50);
const SLOW_DOWN_BY: Duration = Duration::from_secs(5);
const SHORTEST_INTERVAL: Duration = Duration::from_secs(1);
const BROWSER_WAITS: Duration = Duration::from_secs(600);
const BROWSER_SENDS_WITHIN: Duration = Duration::from_secs(5);
const LONGEST_REQUEST_LINE: u64 = 16 << 10;
const CALLBACK: &str = "/callback";

/// Why a sign-in gave no tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoGrant {
    Cancelled,
    /// The user said no on the site.
    Denied,
    TooLate,
    /// The site has no sign-in of this kind.
    NotOffered,
    Failed(VcsFailure),
}

impl From<VcsFailure> for NoGrant {
    fn from(failure: VcsFailure) -> Self {
        Self::Failed(failure)
    }
}

/// What the user types on the site's page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInCode {
    pub code: String,
    pub address: String,
    pub ends_in: Duration,
}

/// Signs in with a code that the user types on the site's page, which `show` gets.
pub fn grant_by_code(
    transport: &dyn HttpTransport,
    instance: &HostInstance,
    cancel: &AtomicBool,
    show: impl FnOnce(SignInCode),
) -> Result<TokenGrant, NoGrant> {
    let started = Instant::now();
    let wait = |pause: Duration| {
        let until = Instant::now() + pause;
        while Instant::now() < until {
            if cancel.load(Ordering::Relaxed) {
                return Err(NoGrant::Cancelled);
            }
            thread::sleep(LOOK_AGAIN);
        }
        Ok(started.elapsed())
    };
    poll_for_grant(transport, instance, wait, show)
}

/// `wait` pauses and says how long the sign-in has lasted.
fn poll_for_grant(
    transport: &dyn HttpTransport,
    instance: &HostInstance,
    mut wait: impl FnMut(Duration) -> Result<Duration, NoGrant>,
    show: impl FnOnce(SignInCode),
) -> Result<TokenGrant, NoGrant> {
    let (address, client_id) = instance
        .device_code_url()
        .zip(instance.client_id.as_deref())
        .ok_or(NoGrant::NotOffered)?;
    let challenge = start_device_code(transport, &address, client_id, instance.scopes())?
        .ok_or(NoGrant::NotOffered)?;
    if !instance.is_at(&challenge.verification_uri) {
        let message = "The site named a sign-in page on another site.";
        return Err(VcsFailure::new(VcsProblem::Failed, message).into());
    }
    let ends_in = Duration::from_secs(challenge.expires_in);
    let mut interval = Duration::from_secs(challenge.interval).max(SHORTEST_INTERVAL);
    show(SignInCode {
        code: challenge.user_code,
        address: challenge.verification_uri,
        ends_in,
    });
    while wait(interval)? < ends_in {
        let token_url = instance.token_url();
        match poll_device_code(transport, &token_url, client_id, &challenge.device_code) {
            Ok(DevicePollStatus::Authorized(grant)) => return Ok(grant),
            Ok(DevicePollStatus::SlowDown) => interval += SLOW_DOWN_BY,
            Ok(DevicePollStatus::Denied) => return Err(NoGrant::Denied),
            Ok(DevicePollStatus::Ended) => return Err(NoGrant::TooLate),
            // The network may come back before the code ends.
            Ok(DevicePollStatus::Pending) => {}
            Err(failure) if failure.problem == VcsProblem::Unreachable => {}
            Err(failure) => return Err(failure.into()),
        }
    }
    Err(NoGrant::TooLate)
}

/// Signs in on the page that `open` gets. The browser brings the answer to this computer's own
/// address, where only this sign-in's page may bring it.
pub fn grant_in_browser(
    transport: &dyn HttpTransport,
    instance: &HostInstance,
    cancel: &AtomicBool,
    open: impl FnOnce(String),
) -> Result<TokenGrant, NoGrant> {
    let (address, client_id) = instance
        .authorize_url()
        .zip(instance.client_id.as_deref())
        .ok_or(NoGrant::NotOffered)?;
    let cannot_listen = |e: std::io::Error| {
        VcsFailure::new(
            VcsProblem::Failed,
            format!("The browser can't answer HikariSub: {e}"),
        )
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(cannot_listen)?;
    listener.set_nonblocking(true).map_err(cannot_listen)?;
    let port = listener.local_addr().map_err(cannot_listen)?.port();
    let redirect = format!("http://{}:{port}{CALLBACK}", Ipv4Addr::LOCALHOST);
    let request = build_pkce_request(&address, client_id, &redirect, instance.scopes())?;
    open(request.authorize_url.clone());

    let until = Instant::now() + BROWSER_WAITS;
    while Instant::now() < until {
        if cancel.load(Ordering::Relaxed) {
            return Err(NoGrant::Cancelled);
        }
        let Ok((stream, _)) = listener.accept() else {
            thread::sleep(LOOK_AGAIN);
            continue;
        };
        if let Some(code) = answered_code(stream, &request)? {
            let token_url = instance.token_url();
            let verifier = &request.verifier;
            return Ok(exchange_pkce_code(
                transport, &token_url, client_id, &redirect, &code, verifier,
            )?);
        }
    }
    Err(NoGrant::TooLate)
}

/// The code in the browser's request, or `None` for a request that isn't this sign-in's answer.
fn answered_code(stream: TcpStream, request: &PkceRequest) -> Result<Option<String>, NoGrant> {
    let target = read_target(&stream);
    let answer = target.and_then(|target| read_answer(&target, &request.state));
    let page = match &answer {
        None => {
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()
        }
        Some(_) => {
            let text = "HikariSub has the answer. You can close this page.";
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            )
        }
    };
    let _ = (&stream).write_all(page.as_bytes());
    answer.transpose()
}

fn read_target(stream: &TcpStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(BROWSER_SENDS_WITHIN)).ok()?;
    let mut lines = BufReader::new(stream.take(LONGEST_REQUEST_LINE)).lines();
    let first = lines.next()?.ok()?;
    for line in lines {
        if line.ok()?.is_empty() {
            break;
        }
    }
    let target = first.strip_prefix("GET ")?.split(' ').next()?;
    Some(target.to_owned())
}

fn read_answer(target: &str, state: &str) -> Option<Result<String, NoGrant>> {
    let address = Url::parse("http://127.0.0.1").ok()?.join(target).ok()?;
    let value = |wanted: &str| {
        let mut pairs = address.query_pairs();
        let found = pairs.find(|(name, _)| name == wanted);
        found.map(|(_, value)| value.into_owned())
    };
    if address.path() != CALLBACK || value("state").as_deref() != Some(state) {
        return None;
    }
    match (value("code"), value("error")) {
        (Some(code), None) if !code.is_empty() => Some(Ok(code)),
        (_, Some(error)) if error == "access_denied" => Some(Err(NoGrant::Denied)),
        (_, error) => {
            let message = format!("The site refused: {}", error.unwrap_or_default());
            Some(Err(VcsFailure::new(VcsProblem::Failed, message).into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use serde_json::json;

    use super::*;
    use crate::hosts::{HttpRequest, HttpResponse};

    /// Answers the requests in order and keeps what was sent.
    struct Script {
        answers: Mutex<Vec<(u16, serde_json::Value)>>,
        sent: Mutex<Vec<String>>,
    }

    impl Script {
        fn new(answers: &[(u16, serde_json::Value)]) -> Self {
            Self {
                answers: Mutex::new(answers.iter().rev().cloned().collect()),
                sent: Mutex::default(),
            }
        }
    }

    impl HttpTransport for Script {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, VcsFailure> {
            let body = String::from_utf8(request.body.unwrap_or_default()).unwrap();
            self.sent
                .lock()
                .unwrap()
                .push(format!("{} {body}", request.url));
            let answer = self.answers.lock().unwrap().pop();
            let (status, body) =
                answer.ok_or_else(|| VcsFailure::new(VcsProblem::Unreachable, "down"))?;
            Ok(HttpResponse {
                status,
                headers: Vec::new(),
                body: body.to_string().into_bytes(),
            })
        }
    }

    fn by_code(
        instance: &HostInstance,
        answers: &[(u16, serde_json::Value)],
    ) -> (Result<TokenGrant, NoGrant>, Vec<u64>) {
        let (mut waits, mut lasted) = (Vec::new(), Duration::ZERO);
        let wait = |pause: Duration| {
            waits.push(pause.as_secs());
            lasted += pause;
            Ok(lasted)
        };
        let result = poll_for_grant(&Script::new(answers), instance, wait, |_| {});
        (result, waits)
    }

    #[test]
    fn a_code_is_asked_about_until_the_site_decides_or_it_ends() {
        let github = HostInstance::github_com();
        let started = |page: &str| {
            let code = json!({
                "device_code": "dev", "user_code": "ABCD-1234", "verification_uri": page,
                "expires_in": 60, "interval": 5
            });
            (200, code)
        };
        let start = started("https://github.com/login/device");
        let error = |name: &str| (200, json!({ "error": name }));
        let (pending, slow) = (error("authorization_pending"), error("slow_down"));
        let given = (200, json!({ "access_token": "token" }));

        let (grant, waits) = by_code(&github, &[start.clone(), pending, slow, given]);
        assert_eq!(grant.unwrap().access_token, "token");
        assert_eq!(waits, [5, 5, 10]);

        let (denied, _) = by_code(&github, &[start.clone(), error("access_denied")]);
        assert_eq!(denied.unwrap_err(), NoGrant::Denied);
        let (offline, waits) = by_code(&github, &[start]);
        assert_eq!((offline.unwrap_err(), waits.len()), (NoGrant::TooLate, 12));

        let (elsewhere, waits) = by_code(&github, &[started("https://evil.example/device")]);
        assert!(matches!(elsewhere, Err(NoGrant::Failed(_))) && waits.is_empty());
        let (old, _) = by_code(&HostInstance::gitlab_com(), &[(404, json!({}))]);
        assert_eq!(old.unwrap_err(), NoGrant::NotOffered);
    }

    fn get(address: &str) -> String {
        let address = Url::parse(address).unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", address.port().unwrap())).unwrap();
        let target = &address[url::Position::BeforePath..];
        write!(stream, "GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    #[test]
    fn a_browser_sign_in_takes_only_the_answer_to_its_own_page() {
        let site = Script::new(&[(200, json!({ "access_token": "token" }))]);
        let browser = |page: String| {
            thread::spawn(move || {
                let page = Url::parse(&page).unwrap();
                let value = |wanted: &str| {
                    let found = page.query_pairs().find(|(name, _)| name == wanted);
                    found.unwrap().1.into_owned()
                };
                let redirect = value("redirect_uri");
                let forged = get(&format!("{redirect}?code=forged&state=guess"));
                assert!(forged.starts_with("HTTP/1.1 404"));
                let state = value("state");
                assert!(get(&format!("{redirect}?code=real&state={state}")).contains("200 OK"));
            });
        };
        let forgejo = HostInstance::codeberg_org();
        let grant = grant_in_browser(&site, &forgejo, &AtomicBool::new(false), browser);
        assert_eq!(grant.unwrap().access_token, "token");
        let sent = site.sent.lock().unwrap().join("\n");
        assert!(sent.starts_with("https://codeberg.org/login/oauth/access_token "));
        assert!(sent.contains("code=real&") && sent.contains("code_verifier="));

        let cancelled = AtomicBool::new(true);
        let stopped = grant_in_browser(&site, &forgejo, &cancelled, |_| {});
        assert_eq!(stopped.unwrap_err(), NoGrant::Cancelled);
        let github = HostInstance::github_com();
        let refused = grant_in_browser(&site, &github, &cancelled, |_| {});
        assert_eq!(refused.unwrap_err(), NoGrant::NotOffered);
    }
}

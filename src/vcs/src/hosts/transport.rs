use std::io::Read as _;
use std::time::Duration;

use hikari_net_sys::{SystemProxy, client_config, send_through, system_proxy_for};
use url::Url;

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::{HttpRequest, HttpResponse, HttpTransport};

/// Covers a whole request once its proxy is known. Other running copies wait for as long while a sign-in is renewed.
const TIME_LIMIT: Duration = Duration::from_secs(30);
const LONGEST_ANSWER: u64 = 32 << 20;

type ProxyFor = Box<dyn Fn(&Url) -> Option<SystemProxy> + Send + Sync>;

/// HTTPS to the Hosts, with the system's certificates and through its proxy.
pub struct HttpsTransport {
    agent: ureq::Agent,
    proxy_for: ProxyFor,
}

impl HttpsTransport {
    pub fn new() -> Self {
        Self::with(TIME_LIMIT, true)
    }

    fn with(time_limit: Duration, https_only: bool) -> Self {
        let config = client_config(|config| {
            config
                .https_only(https_only)
                .timeout_global(Some(time_limit))
        });
        Self {
            agent: ureq::Agent::new_with_config(config),
            proxy_for: Box::new(system_proxy_for),
        }
    }
}

impl Default for HttpsTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpTransport for HttpsTransport {
    fn send(&self, request: HttpRequest) -> Result<HttpResponse, VcsFailure> {
        let invalid = || failed("The request to the site isn't valid.");
        let address = Url::parse(&request.url).map_err(|_| invalid())?;
        let mut builder = ureq::http::Request::builder()
            .method(request.method.as_str())
            .uri(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        let http_request = builder
            .body(request.body.unwrap_or_default())
            .map_err(|_| invalid())?;
        let proxy = (self.proxy_for)(&address);
        let response = send_through(&self.agent, proxy.as_ref(), http_request);
        let response = response.map_err(|e| explain(&e))?;

        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
            .collect();
        let mut body = Vec::new();
        let mut reader = response.into_body().into_reader().take(LONGEST_ANSWER + 1);
        reader
            .read_to_end(&mut body)
            .map_err(|e| explain(&ureq::Error::from(e)))?;
        if body.len() as u64 > LONGEST_ANSWER {
            return Err(VcsFailure::new(
                VcsProblem::TooLarge,
                "The site's answer is too large.",
            ));
        }
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

fn failed(message: impl Into<String>) -> VcsFailure {
    VcsFailure::new(VcsProblem::Failed, message)
}

fn unreachable(message: impl Into<String>) -> VcsFailure {
    VcsFailure::new(VcsProblem::Unreachable, message)
}

fn explain(error: &ureq::Error) -> VcsFailure {
    match error {
        ureq::Error::Timeout(_) => VcsFailure::new(
            VcsProblem::TimedOut,
            "The site didn't answer within the time limit.",
        ),
        ureq::Error::HostNotFound => unreachable("The site wasn't found."),
        other => unreachable(format!("The site can't be reached: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn signed_request(site: &TcpListener) -> HttpRequest {
        HttpRequest {
            method: "GET".to_owned(),
            url: format!("http://{}/user", site.local_addr().unwrap()),
            headers: vec![("Authorization".to_owned(), "Bearer tok".to_owned())],
            body: None,
        }
    }

    #[test]
    fn a_redirect_to_another_site_is_the_answer_and_that_site_gets_no_request() {
        let site = TcpListener::bind("127.0.0.1:0").unwrap();
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        other.set_nonblocking(true).unwrap();
        let request = signed_request(&site);
        let elsewhere = format!("http://{}/user", other.local_addr().unwrap());
        let answers = thread::spawn(move || {
            let (stream, _) = site.accept().unwrap();
            let lines = BufReader::new(&stream).lines();
            let head: Vec<String> = lines
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .collect();
            write!(
                &stream,
                "HTTP/1.1 307 Moved\r\nLocation: {elsewhere}\r\nContent-Length: 0\r\n\r\n"
            )
            .unwrap();
            head
        });
        let response = HttpsTransport::with(TIME_LIMIT, false)
            .send(request)
            .unwrap();
        assert_eq!(response.status, 307);
        let sent = answers.join().unwrap().join("\n").to_ascii_lowercase();
        assert!(sent.contains("authorization: bearer tok"));
        let reached = other.accept().map(|_| ());
        assert_eq!(reached.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    }

    #[test]
    fn a_proxy_gets_the_sites_name_and_the_token_only_inside_tls() {
        const TLS_HANDSHAKE: u8 = 0x16;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let proxy = SystemProxy::parse(&format!("http://ana:s3cret@{address}"));
        let seen = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut asked = String::new();
            while !asked.ends_with("\r\n\r\n") {
                reader.read_line(&mut asked).unwrap();
            }
            write!(&stream, "HTTP/1.1 200 OK\r\n\r\n").unwrap();
            let tunnelled = reader.fill_buf().unwrap().to_vec();
            (asked, tunnelled)
        });
        let transport = HttpsTransport {
            proxy_for: Box::new(move |_| proxy.clone()),
            ..HttpsTransport::new()
        };
        let failure = transport.send(HttpRequest {
            method: "GET".to_owned(),
            url: "https://git.example.invalid/user".to_owned(),
            headers: vec![("Authorization".to_owned(), "Bearer tok".to_owned())],
            body: None,
        });
        let (asked, tunnelled) = seen.join().unwrap();
        assert!(
            asked.starts_with("CONNECT git.example.invalid:443 "),
            "{asked}"
        );
        assert!(!asked.contains("Bearer"), "{asked}");
        assert_eq!(tunnelled[0], TLS_HANDSHAKE);
        assert!(!String::from_utf8_lossy(&tunnelled).contains("Bearer"));
        let failure = failure.unwrap_err().to_string();
        assert!(
            !failure.contains("s3cret") && !failure.contains("tok"),
            "{failure}"
        );
    }

    #[test]
    fn a_site_that_hangs_ends_at_the_time_limit_and_plain_http_is_never_sent() {
        let site = TcpListener::bind("127.0.0.1:0").unwrap();
        let hanging = HttpsTransport::with(Duration::from_millis(50), false);
        let failure = hanging.send(signed_request(&site)).unwrap_err();
        assert_eq!(failure.problem, VcsProblem::TimedOut);

        let unused = TcpListener::bind("127.0.0.1:0").unwrap();
        unused.set_nonblocking(true).unwrap();
        assert!(HttpsTransport::new().send(signed_request(&unused)).is_err());
        assert!(unused.accept().is_err());
    }
}

use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hikari_updates::{FetchError, LocalFileTransport, UpdateTransport, download_deadline_ms};

const MAX_HOPS: usize = 6;
const API_HOST: &str = "api.github.com";
const PROGRESS_FLOOR_BYTES: usize = 1 << 20;

pub(crate) type ProgressSink = Arc<dyn Fn(u64, u64) + Send + Sync>;

/// HTTPS transport for the GitHub release feed: every redirect hop must stay on a release host.
pub(crate) struct HttpsUpdateTransport {
    agent: ureq::Agent,
    user_agent: String,
    progress: Option<ProgressSink>,
    allow_local: bool,
}

impl HttpsUpdateTransport {
    pub(crate) fn new(version: &str, progress: Option<ProgressSink>, allow_local: bool) -> Self {
        let native = rustls_native_certs::load_native_certs();
        let certs: Vec<ureq::tls::Certificate<'static>> = native
            .certs
            .into_iter()
            .map(|der| ureq::tls::Certificate::from_der(der.as_ref()).to_owned())
            .collect();
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .root_certs(ureq::tls::RootCerts::new_with_certs(&certs))
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            user_agent: format!("HikariSub/{version}"),
            progress,
            allow_local,
        }
    }
}

fn host_of(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(['@', ':']) {
        return None;
    }
    Some(authority)
}

fn allowed_host(host: &str) -> bool {
    host.eq_ignore_ascii_case(API_HOST) || hikari_updates::is_allowed_download_host(host)
}

fn resolve_location(current: &str, location: &str) -> Option<String> {
    if location.starts_with("https://") {
        return Some(location.to_owned());
    }
    if location.starts_with('/') && !location.starts_with("//") {
        let host = host_of(current)?;
        return Some(format!("https://{host}{location}"));
    }
    None
}

impl UpdateTransport for HttpsUpdateTransport {
    fn fetch(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, FetchError> {
        if url.starts_with("file://") {
            if self.allow_local {
                return LocalFileTransport.fetch(url, max_bytes);
            }
            return Err(FetchError::Io("local feeds are off".to_owned()));
        }
        let deadline = Instant::now()
            + Duration::from_millis(
                download_deadline_ms(i64::try_from(max_bytes).unwrap_or(i64::MAX)).max(30_000)
                    as u64,
            );
        let mut next = url.to_owned();
        for _ in 0..MAX_HOPS {
            let host = host_of(&next).ok_or_else(|| FetchError::Io("not an https URL".into()))?;
            if !allowed_host(host) {
                return Err(FetchError::Io(format!("{host} is not a release host")));
            }
            let mut request = self.agent.get(&next).header("User-Agent", &self.user_agent);
            if host.eq_ignore_ascii_case(API_HOST) {
                request = request.header("Accept", "application/vnd.github+json");
            }
            let response = request
                .call()
                .map_err(|err| FetchError::Io(err.to_string()))?;
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let location = response
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or(FetchError::Status(status))?;
                next = resolve_location(&next, location).ok_or(FetchError::Status(status))?;
                continue;
            }
            if status != 200 {
                return Err(FetchError::Status(status));
            }
            let mut reader = response
                .into_body()
                .into_reader()
                .take((max_bytes as u64).saturating_add(1));
            let report = self
                .progress
                .as_ref()
                .filter(|_| max_bytes >= PROGRESS_FLOOR_BYTES);
            let mut body = Vec::new();
            let mut chunk = vec![0u8; 64 * 1024];
            loop {
                if Instant::now() > deadline {
                    return Err(FetchError::Io("the download timed out".to_owned()));
                }
                let n = reader
                    .read(&mut chunk)
                    .map_err(|err| FetchError::Io(err.to_string()))?;
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..n]);
                if body.len() > max_bytes {
                    return Err(FetchError::TooLarge);
                }
                if let Some(report) = report {
                    report(body.len() as u64, max_bytes as u64);
                }
            }
            return Ok(body);
        }
        Err(FetchError::Io("too many redirects".to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_stay_on_release_hosts() {
        assert_eq!(
            resolve_location(
                "https://github.com/altqx/hikari/releases/download/v1/a",
                "https://release-assets.githubusercontent.com/x"
            )
            .as_deref()
            .and_then(host_of),
            Some("release-assets.githubusercontent.com")
        );
        assert_eq!(
            resolve_location("https://github.com/a", "/b").as_deref(),
            Some("https://github.com/b")
        );
        assert_eq!(
            resolve_location("https://github.com/a", "//evil.test/b"),
            None
        );
        assert_eq!(
            resolve_location("https://github.com/a", "http://github.com/b"),
            None
        );
        assert!(host_of("https://user@github.com/x").is_none());
        assert!(host_of("https://github.com:444/x").is_none());
        assert!(allowed_host("API.GITHUB.COM"));
        assert!(!allowed_host("github.com.evil.test"));
    }
}

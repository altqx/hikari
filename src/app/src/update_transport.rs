use std::io::Read;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use hikari_updates::{FetchError, LocalFileTransport, UpdateTransport, download_deadline_ms};

const MAX_HOPS: usize = 6;
const API_HOST: &str = "api.github.com";
const PROGRESS_FLOOR_BYTES: usize = 1 << 20;

pub(crate) type ProgressSink = Arc<dyn Fn(u64, u64) + Send + Sync>;
pub(crate) type CancelCheck = Arc<dyn Fn() -> bool + Send + Sync>;

pub(crate) enum Conditional {
    NotModified,
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
}

pub(crate) struct HttpsUpdateTransport {
    agent: LazyLock<ureq::Agent>,
    user_agent: String,
    progress: Option<ProgressSink>,
    cancel: Option<CancelCheck>,
    test_feed: Option<String>,
}

impl HttpsUpdateTransport {
    pub(crate) fn new(
        version: &str,
        progress: Option<ProgressSink>,
        test_feed: Option<String>,
    ) -> Self {
        Self {
            agent: LazyLock::new(release_agent),
            user_agent: format!("HikariSub/{version}"),
            progress,
            cancel: None,
            test_feed,
        }
    }

    pub(crate) fn with_cancel(mut self, cancel: CancelCheck) -> Self {
        self.cancel = Some(cancel);
        self
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|check| check())
    }

    pub(crate) fn fetch_conditional(
        &self,
        url: &str,
        etag: Option<&str>,
        max_bytes: usize,
    ) -> Result<Conditional, FetchError> {
        if url.starts_with("file://") {
            if self.is_cancelled() {
                return Err(FetchError::Io("cancelled".to_owned()));
            }
            if self.test_feed.is_some() {
                let bytes = LocalFileTransport.fetch(url, max_bytes)?;
                return Ok(Conditional::Body { bytes, etag: None });
            }
            return Err(FetchError::Io("local feeds are off".to_owned()));
        }
        let test_origin = self.test_feed.as_deref();
        let deadline = Instant::now()
            + Duration::from_millis(
                download_deadline_ms(i64::try_from(max_bytes).unwrap_or(i64::MAX)).max(30_000)
                    as u64,
            );
        let mut next = url.to_owned();
        for _ in 0..MAX_HOPS {
            let on_test_feed = test_origin.is_some() && origin_of(&next) == test_origin;
            let host = if on_test_feed {
                ""
            } else {
                let host =
                    host_of(&next).ok_or_else(|| FetchError::Io("not an https URL".into()))?;
                if !allowed_host(host) {
                    return Err(FetchError::Io(format!("{host} is not a release host")));
                }
                host
            };
            let mut request =
                ureq::http::Request::get(&next).header("User-Agent", &self.user_agent);
            if host.eq_ignore_ascii_case(API_HOST) {
                request = request.header("Accept", "application/vnd.github+json");
            }
            if let Some(etag) = etag.filter(|value| !value.is_empty()) {
                request = request.header("If-None-Match", etag);
            }
            if self.is_cancelled() {
                return Err(FetchError::Io("cancelled".to_owned()));
            }
            let request = request
                .body(())
                .map_err(|err| FetchError::Io(err.to_string()))?;
            let response = hikari_net_sys::send(&self.agent, request)
                .map_err(|err| FetchError::Io(err.to_string()))?;
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let location = response
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or(FetchError::Status(status))?;
                next = if on_test_feed && location.starts_with('/') {
                    format!("{}{location}", test_origin.unwrap_or_default())
                } else {
                    resolve_location(&next, location).ok_or(FetchError::Status(status))?
                };
                continue;
            }
            if status == 304 {
                return Ok(Conditional::NotModified);
            }
            if status != 200 {
                return Err(FetchError::Status(status));
            }
            let response_etag = response
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .filter(|v| !v.is_empty())
                .map(str::to_owned);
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
                if self.is_cancelled() {
                    return Err(FetchError::Io("cancelled".to_owned()));
                }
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
            return Ok(Conditional::Body {
                bytes: body,
                etag: response_etag,
            });
        }
        Err(FetchError::Io("too many redirects".to_owned()))
    }
}

fn release_agent() -> ureq::Agent {
    ureq::Agent::new_with_config(hikari_net_sys::client_config(|config| {
        config
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
    }))
}

pub(crate) fn origin_of(url: &str) -> Option<&str> {
    let scheme_end = url.find("://")? + 3;
    let end = url[scheme_end..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |i| scheme_end + i);
    (end > scheme_end).then(|| &url[..end])
}

pub(crate) fn host_of(url: &str) -> Option<&str> {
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
        match self.fetch_conditional(url, None, max_bytes)? {
            Conditional::Body { bytes, .. } => Ok(bytes),
            Conditional::NotModified => Err(FetchError::Status(304)),
        }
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

    #[test]
    fn only_release_hosts_over_https_are_allowed() {
        for (url, allowed) in [
            (
                "https://github.com/altqx/hikari/releases/download/v0.1.0/SHA256SUMS",
                true,
            ),
            (
                "https://objects.githubusercontent.com/release/SHA256SUMS",
                true,
            ),
            (
                "https://release-assets.githubusercontent.com/release/SHA256SUMS",
                true,
            ),
            (
                "https://evil.example/releases/download/v0.1.0/SHA256SUMS",
                false,
            ),
            (
                "http://github.com/altqx/hikari/releases/download/v0.1.0/SHA256SUMS",
                false,
            ),
        ] {
            assert_eq!(
                host_of(url).is_some_and(hikari_updates::is_allowed_download_host),
                allowed,
                "{url}"
            );
        }
    }
}

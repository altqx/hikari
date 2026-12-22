use std::io::ErrorKind;
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::sync::{Arc, Mutex, Weak};

use hikari_plugin_protocol::plugin_origin_url;

use crate::protocol::{PLUGIN_SCHEME, ProtocolResponse};

pub const LIMITS_MISSING_ERROR: &str =
    "The web view on this system can’t apply the limits that plugin panels need.";

const HOST_NO_PLUGIN_HAS: &str = "limits-check";
const PAGE: &str = "limits.html";
const SCRIPT: &str = "limits.js";
const CHECK_CSP: &str = "default-src 'none'; script-src 'self'; img-src http://127.0.0.1:*; connect-src http://127.0.0.1:*";

/// Held by a panel whose web view runs with its limits applied.
#[derive(Clone, Debug)]
pub struct LimitsToken {
    _open: Arc<()>,
}

/// Remembers that a backend's web views apply their limits, for as long as one of them is open.
#[derive(Clone, Debug, Default)]
pub struct LimitsProof(Arc<Mutex<Weak<()>>>);

impl LimitsProof {
    pub fn current(&self) -> Option<LimitsToken> {
        let open = self.0.lock().unwrap_or_else(|e| e.into_inner());
        open.upgrade().map(|open| LimitsToken { _open: open })
    }

    pub(crate) fn prove(&self) -> LimitsToken {
        let mut open = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let token = open.upgrade().unwrap_or_default();
        *open = Arc::downgrade(&token);
        LimitsToken { _open: token }
    }
}

/// Local listeners that a web view with its limits applied can't reach.
pub(crate) struct LimitsCheck {
    requests: TcpListener,
    datagrams: UdpSocket,
}

impl LimitsCheck {
    pub(crate) fn start() -> std::io::Result<Self> {
        let requests = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        requests.set_nonblocking(true)?;
        let datagrams = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        datagrams.set_nonblocking(true)?;
        Ok(Self {
            requests,
            datagrams,
        })
    }

    pub(crate) fn url(&self, https_scheme: bool) -> std::io::Result<String> {
        let page = plugin_origin_url(HOST_NO_PLUGIN_HAS, PAGE, https_scheme);
        let requests = self.requests.local_addr()?.port();
        let datagrams = self.datagrams.local_addr()?.port();
        Ok(format!("{page}#{requests}-{datagrams}"))
    }

    pub(crate) fn nothing_arrived(&self) -> bool {
        let waiting = |kind| kind == ErrorKind::WouldBlock;
        self.requests
            .accept()
            .is_err_and(|error| waiting(error.kind()))
            && self
                .datagrams
                .recv(&mut [0; 1])
                .is_err_and(|error| waiting(error.kind()))
    }
}

pub(crate) fn is_check_host(host: &str) -> bool {
    host.strip_prefix(PLUGIN_SCHEME)
        .and_then(|host| host.strip_prefix('.'))
        .unwrap_or(host)
        == HOST_NO_PLUGIN_HAS
}

pub(crate) fn is_check_page(url: &str) -> bool {
    [false, true].iter().any(|&https_scheme| {
        let page = plugin_origin_url(HOST_NO_PLUGIN_HAS, PAGE, https_scheme);
        url.split('#').next() == Some(page.as_str())
    })
}

pub(crate) fn check_file(request_path: &str) -> Option<ProtocolResponse> {
    let (content_type, body) = match request_path.trim_start_matches('/') {
        PAGE => (
            "text/html; charset=utf-8",
            include_str!("limits_check.html"),
        ),
        SCRIPT => (
            "text/javascript; charset=utf-8",
            include_str!("limits_check.js"),
        ),
        _ => return None,
    };
    Some(ProtocolResponse {
        status: 200,
        content_type,
        csp: Some(CHECK_CSP),
        body: body.as_bytes().to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_plugin_shares_the_check_pages_origin() {
        assert!(!hikari_plugin_protocol::is_plugin_id(HOST_NO_PLUGIN_HAS));
    }
}

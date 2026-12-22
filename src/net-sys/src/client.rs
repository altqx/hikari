use std::sync::OnceLock;

use ureq::config::{Config, ConfigBuilder};
use ureq::typestate::AgentScope;
use ureq::{Agent, AsSendBody, Body, Proxy, http};
use url::Url;

use crate::proxy::{SystemProxy, system_proxy_for};

/// The setup of every HTTPS client: the system's certificates, no redirect followed, and every
/// status returned as an answer. `limits` adds what its use needs. Send its requests with [`send`].
pub fn client_config(
    limits: impl FnOnce(ConfigBuilder<AgentScope>) -> ConfigBuilder<AgentScope>,
) -> Config {
    static CERTIFICATES: OnceLock<ureq::tls::RootCerts> = OnceLock::new();
    let certificates = CERTIFICATES.get_or_init(|| {
        let native: Vec<_> = rustls_native_certs::load_native_certs()
            .certs
            .into_iter()
            .map(|der| ureq::tls::Certificate::from_der(der.as_ref()).to_owned())
            .collect();
        ureq::tls::RootCerts::new_with_certs(&native)
    });
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(certificates.clone())
        .build();
    let config = Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None);
    limits(config).build()
}

/// Sends `request` through the system's proxy for its address, if there is one.
///
/// The lookup can take seconds, so call it off the window's thread.
pub fn send<B: AsSendBody>(
    agent: &Agent,
    request: http::Request<B>,
) -> Result<http::Response<Body>, ureq::Error> {
    let address = Url::parse(&request.uri().to_string()).ok();
    let proxy = address.as_ref().and_then(system_proxy_for);
    send_through(agent, proxy.as_ref(), request)
}

/// Sends `request` through `proxy`, or directly when it is `None`.
pub fn send_through<B: AsSendBody>(
    agent: &Agent,
    proxy: Option<&SystemProxy>,
    request: http::Request<B>,
) -> Result<http::Response<Body>, ureq::Error> {
    let proxy = proxy
        .map(|proxy| Proxy::new(proxy.address.as_str().trim_end_matches('/')))
        .transpose()?;
    let request = agent.configure_request(request).proxy(proxy).build();
    agent.run(request)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader};
    use std::net::TcpListener;
    use std::thread;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_request_asks_its_proxy_for_the_site_by_name() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = format!("http://ana:pw@{}", listener.local_addr().unwrap());
        let proxy = SystemProxy::parse(&proxy).unwrap();
        let asked = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let lines = BufReader::new(stream).lines();
            let head = lines
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty());
            head.collect::<Vec<_>>().join("\n")
        });
        let agent = Agent::new_with_config(client_config(|config| {
            config.timeout_global(Some(Duration::from_secs(20)))
        }));
        let request = http::Request::get("https://git.example.invalid/user")
            .header("Authorization", "Bearer tok")
            .body(())
            .unwrap();
        assert!(send_through(&agent, Some(&proxy), request).is_err());
        let asked = asked.join().unwrap();
        assert!(
            asked.starts_with("CONNECT git.example.invalid:443"),
            "{asked}"
        );
        assert!(asked.contains("Basic YW5hOnB3"), "{asked}");
        assert!(!asked.contains("Bearer tok"), "{asked}");
    }
}

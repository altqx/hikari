use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use hikari_ai::features::AiFeaturePorts;
use hikari_ai::signin::{AiSignIn, HttpResponse, SignInClock, SignInEndpoints, SignInHttp};
use url::Url;

const REPLY_LIMIT: u64 = 1024 * 1024;
const POST_TIMEOUT: Duration = Duration::from_secs(60);

struct AppSignInHttp(LazyLock<ureq::Agent>);

fn agent() -> ureq::Agent {
    ureq::Agent::new_with_config(hikari_net_sys::client_config(|config| {
        config.timeout_global(Some(POST_TIMEOUT))
    }))
}

impl SignInHttp for AppSignInHttp {
    fn post(&self, url: &Url, content_type: &str, body: &[u8]) -> Result<HttpResponse, String> {
        let request = ureq::http::Request::post(url.as_str())
            .header("Content-Type", content_type)
            .header("Accept", "application/json")
            .body(body)
            .map_err(|err| err.to_string())?;
        let mut response = hikari_net_sys::send(&self.0, request).map_err(|err| err.to_string())?;
        let headers: HashMap<String, String> = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
            })
            .collect();
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(REPLY_LIMIT)
            .read_to_vec()
            .map_err(|err| err.to_string())?;
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

fn endpoints() -> SignInEndpoints {
    let mut endpoints = SignInEndpoints::default();
    if cfg!(debug_assertions)
        && let Some(api) = std::env::var("HIKARISUB_OPENROUTER_API")
            .ok()
            .and_then(|api| Url::parse(&api).ok())
    {
        endpoints.open_router_api = api;
    }
    endpoints
}

pub(crate) fn sign_in_port(ports: &mut AiFeaturePorts) {
    ports.sign_in = Some(Arc::new(|keys| {
        AiSignIn::new(
            keys,
            endpoints(),
            Arc::new(AppSignInHttp(LazyLock::new(agent))),
            SignInClock::system(),
        )
    }));
}

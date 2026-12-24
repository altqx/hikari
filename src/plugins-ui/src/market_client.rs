use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::{RenderImage, SvgRenderer, SvgSize, size};
use hikari_minisign::{MAX_SIGNATURE_BYTES, PublicKey, parse_public_key};
use hikari_plugin_runtime::marketplace::{
    IndexRefusal, ListedVersion, MARKETPLACE_KEY, MAX_INDEX_BYTES, MAX_INDEX_TEXTS_BYTES,
    MarketIndex, MarketTexts, listed_package_problem, read_index, read_index_texts,
};
use hikari_plugin_runtime::media::{icon_problem, screenshot_problem};
use hikari_plugin_runtime::net::{
    BodyEncoding, HttpRequest, HttpTransport, NetError, transfer_timeout_ms,
};
use hikari_plugin_runtime::package::{PackageFile, PackageProblem, unpack_package};
use hikari_theme::IconColours;
use image::Frame;

use crate::coordination::parse_url_authority;

const MARKETPLACE: &str = "https://marketplace.hikarisub.org/";
pub(crate) const MAX_ICON_BYTES: usize = 256 * 1024;
const MAX_SCREENSHOT_BYTES: usize = 2 * 1024 * 1024;
const ICON_PIXELS: u32 = 96;
const SCREENSHOT_PIXELS: (u32, u32) = (400, 224);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexProblem {
    Unreachable(String),
    Refused(IndexRefusal),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadProblem {
    OtherOrigin,
    Failed(String),
    NotAsListed(String),
    Package(PackageProblem),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaKind {
    /// Drawn in the theme's colours.
    Icon(IconColours),
    Screenshot,
}

/// Whether `target` has the scheme, host and port of `base`.
pub fn same_origin_url(base: &str, target: &str) -> bool {
    let origin = |url: &str| {
        let (scheme, rest) = url.split_once("://")?;
        let (host, port) = parse_url_authority(rest)?;
        let default_port = scheme.eq_ignore_ascii_case("https").then_some(443);
        (!scheme.is_empty()).then(|| {
            (
                scheme.to_ascii_lowercase(),
                host.to_ascii_lowercase(),
                port.or(default_port),
            )
        })
    };
    origin(base).is_some_and(|base| Some(base) == origin(target))
}

pub(crate) fn decode_media(
    file: &PackageFile,
    kind: MediaKind,
    svg: &SvgRenderer,
) -> Option<Arc<RenderImage>> {
    let problem = match kind {
        MediaKind::Icon(_) => icon_problem(file),
        MediaKind::Screenshot => screenshot_problem(file),
    };
    if problem.is_some() {
        return None;
    }
    if let MediaKind::Icon(colours) = kind
        && file.path.ends_with(".svg")
    {
        let parsed = svg.parse_svg(&colours.tint(&file.data)).ok()?;
        let side = ICON_PIXELS.into();
        return svg
            .render_parsed(&parsed, SvgSize::Size(size(side, side)))
            .ok();
    }
    let (width, height) = match kind {
        MediaKind::Icon(_) => (ICON_PIXELS, ICON_PIXELS),
        MediaKind::Screenshot => SCREENSHOT_PIXELS,
    };
    let picture = image::load_from_memory(&file.data).ok()?;
    let mut picture = picture.thumbnail(width, height).into_rgba8();
    for pixel in picture.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(picture)])))
}

/// Fetches from one marketplace and lets nothing through that its signed index doesn't vouch for.
///
/// Every call blocks.
#[derive(Clone)]
pub struct MarketClient {
    transport: Arc<dyn HttpTransport>,
    base: String,
    keys: Vec<PublicKey>,
    app_version: String,
}

impl MarketClient {
    pub fn hikarisub(transport: Arc<dyn HttpTransport>, app_version: &str) -> Self {
        let key = parse_public_key(MARKETPLACE_KEY).expect("valid pinned marketplace key");
        Self::new(transport, MARKETPLACE, vec![key], app_version)
    }

    /// `base` ends in `/`.
    pub fn new(
        transport: Arc<dyn HttpTransport>,
        base: &str,
        keys: Vec<PublicKey>,
        app_version: &str,
    ) -> Self {
        Self {
            transport,
            base: base.to_owned(),
            keys,
            app_version: app_version.to_owned(),
        }
    }

    pub fn has_origin_of(&self, url: &str) -> bool {
        same_origin_url(&self.base, url)
    }

    fn get(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        let agent = format!("HikariSub/{}", self.app_version);
        let request = HttpRequest {
            url: url.to_owned(),
            method: "GET".to_owned(),
            headers: BTreeMap::from([("User-Agent".to_owned(), agent)]),
            body: Vec::new(),
            encoding: BodyEncoding::Base64,
            max_response_bytes: limit,
            timeout_ms: transfer_timeout_ms(limit),
        };
        match self.transport.send(&request) {
            Ok(response) if response.status == 200 => Ok(response.body),
            Ok(response) => Err(format!("HTTP {}", response.status)),
            Err(NetError::Refused { message, .. }) => Err(message),
            Err(other) => Err(other.code_label()),
        }
    }

    fn signed(&self, name: &str, limit: usize) -> Result<(Vec<u8>, String), String> {
        let url = format!("{}{name}", self.base);
        let body = self.get(&url, limit)?;
        let signature = self.get(&format!("{url}.minisig"), MAX_SIGNATURE_BYTES)?;
        Ok((body, String::from_utf8_lossy(&signature).into_owned()))
    }

    /// The signed index, unless its serial is lower than `highest_serial`.
    pub fn index(&self, highest_serial: i64) -> Result<MarketIndex, IndexProblem> {
        let (body, signature) = self
            .signed("index.json", MAX_INDEX_BYTES)
            .map_err(IndexProblem::Unreachable)?;
        read_index(&body, &signature, &self.keys, highest_serial).map_err(IndexProblem::Refused)
    }

    /// The listings' texts in other languages for the index with `serial`.
    pub fn texts(&self, serial: i64) -> Option<MarketTexts> {
        let (body, signature) = self.signed("index-i18n.json", MAX_INDEX_TEXTS_BYTES).ok()?;
        read_index_texts(&body, &signature, &self.keys, serial)
    }

    /// A listed icon or screenshot that keeps to the package media rules.
    pub fn media(&self, url: &str, kind: MediaKind, svg: &SvgRenderer) -> Option<Arc<RenderImage>> {
        if !self.has_origin_of(url) {
            return None;
        }
        let limit = match kind {
            MediaKind::Icon(_) => MAX_ICON_BYTES,
            MediaKind::Screenshot => MAX_SCREENSHOT_BYTES,
        };
        let file = PackageFile {
            path: url.split(['?', '#']).next()?.to_owned(),
            data: self.get(url, limit).ok()?,
        };
        decode_media(&file, kind, svg)
    }

    /// The files of a listed package that has the size and SHA-256 the index gives.
    pub fn package(&self, listed: &ListedVersion) -> Result<Vec<PackageFile>, DownloadProblem> {
        if !self.has_origin_of(&listed.url) {
            return Err(DownloadProblem::OtherOrigin);
        }
        let limit = usize::try_from(listed.size).unwrap_or_default();
        let bytes = self
            .get(&listed.url, limit)
            .map_err(DownloadProblem::Failed)?;
        if let Some(problem) = listed_package_problem(listed, &bytes) {
            return Err(DownloadProblem::NotAsListed(problem));
        }
        unpack_package(&bytes).map_err(DownloadProblem::Package)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use hikari_plugin_runtime::marketplace::IndexRefusalKind;
    use hikari_plugin_runtime::net::HttpResponse;

    use super::*;

    struct Site {
        status: u16,
        body: Vec<u8>,
        asked: Mutex<Vec<String>>,
    }

    impl HttpTransport for Site {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, NetError> {
            self.asked.lock().unwrap().push(request.url.clone());
            Ok(HttpResponse {
                status: self.status,
                url: request.url.clone(),
                headers: BTreeMap::new(),
                body: self.body.clone(),
            })
        }
    }

    fn site(status: u16, body: &[u8]) -> (Arc<Site>, MarketClient) {
        let site = Arc::new(Site {
            status,
            body: body.to_vec(),
            asked: Mutex::default(),
        });
        let client = MarketClient::hikarisub(site.clone(), "0.1.0");
        (site, client)
    }

    fn listed(url: &str) -> ListedVersion {
        ListedVersion {
            url: url.to_owned(),
            size: 5,
            sha256: "0".repeat(64),
            ..ListedVersion::default()
        }
    }

    #[test]
    fn nothing_the_index_does_not_vouch_for_gets_through() {
        let own = listed("https://marketplace.hikarisub.org/p/hello.hikariplugin");
        let (elsewhere, client) = site(200, b"hello");
        for url in [
            "https://example.org/p/hello.hikariplugin",
            "https://marketplace.hikarisub.org.example.org/hello.hikariplugin",
            "https://marketplace.hikarisub.org@example.org/hello.hikariplugin",
            "http://marketplace.hikarisub.org/hello.hikariplugin",
            "https://marketplace.hikarisub.org:8443/hello.hikariplugin",
        ] {
            let refused = client.package(&listed(url));
            assert_eq!(refused, Err(DownloadProblem::OtherOrigin), "{url}");
        }
        assert!(elsewhere.asked.lock().unwrap().is_empty());
        assert!(matches!(
            client.package(&own),
            Err(DownloadProblem::NotAsListed(_))
        ));
        assert!(matches!(
            client.index(0),
            Err(IndexProblem::Refused(refusal)) if refusal.kind == IndexRefusalKind::Signature
        ));

        let (_, moved) = site(302, b"hello");
        let problem = DownloadProblem::Failed("HTTP 302".to_owned());
        assert_eq!(moved.package(&own), Err(problem));
    }
}

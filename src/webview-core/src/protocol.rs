use hikari_plugin_protocol::{
    AssetError, PLUGIN_CSP, WebViewPanelSpec, is_same_origin_navigation, plugin_origin_url,
    resolve_plugin_asset,
};
use std::cell::Cell;
use std::path::Path;

use crate::limits::{check_file, is_check_host, is_check_page};

pub const PLUGIN_SCHEME: &str = "hikari-plugin";
pub const MAX_ASSET_BYTES: usize = 16 * 1024 * 1024;
pub const FULL_TRUST_REQUIRED_ERROR: &str = "Only Full trust plugins can ship web view panels.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub csp: Option<&'static str>,
    pub body: Vec<u8>,
}

impl ProtocolResponse {
    fn error(status: u16, msg: &'static [u8]) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            csp: None,
            body: msg.to_vec(),
        }
    }
}

pub fn plugin_url(plugin_id: &str, path: &str, https_scheme: bool) -> String {
    plugin_origin_url(plugin_id, path, https_scheme)
}

/// Keeps a web view on its plugin's own pages. The limits check page opens only as the first page.
pub struct AllowedNavigation {
    plugin_id: String,
    check_page_next: Cell<bool>,
}

impl AllowedNavigation {
    pub fn new(plugin_id: &str, initial_url: &str) -> Self {
        Self {
            plugin_id: plugin_id.to_owned(),
            check_page_next: Cell::new(is_check_page(initial_url)),
        }
    }

    pub fn allows(&self, uri: &str) -> bool {
        let first = self.check_page_next.take();
        is_same_origin_navigation(&self.plugin_id, uri) || (first && is_check_page(uri))
    }
}

pub fn allow_new_window(_uri: &str) -> bool {
    false
}

pub fn validate_panel_entry(spec: &WebViewPanelSpec) -> Result<(), String> {
    if !spec.trust.is_full_trust() {
        return Err(FULL_TRUST_REQUIRED_ERROR.to_string());
    }
    let entry = spec.entry.trim();
    if entry.is_empty() {
        return Err(format!("{}: panel entry path is empty.", spec.dock_id));
    }
    let lower = entry.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || lower.starts_with("javascript:")
        || lower.starts_with("data:")
    {
        return Err(format!(
            "{} uses an external or disallowed URL scheme, which plugin panels can't load.",
            spec.entry
        ));
    }
    match resolve_plugin_asset(&spec.plugin_root, entry) {
        Ok(asset) if asset.bytes.len() > MAX_ASSET_BYTES => Err(format!(
            "{}: entry exceeds the {} MiB size limit.",
            spec.entry,
            MAX_ASSET_BYTES / (1024 * 1024)
        )),
        Ok(_) => Ok(()),
        Err(AssetError::Forbidden) => Err(format!(
            "{}: entry escapes the plugin folder or is forbidden.",
            spec.entry
        )),
        Err(AssetError::NotFound) => Err(format!("{}: entry file not found.", spec.entry)),
        Err(AssetError::Io(err)) => Err(format!("{}: {err}", spec.entry)),
    }
}

/// Serves a request for `hikari-plugin://<plugin_id>/<path>` (Linux) or
/// `https://hikari-plugin.<plugin_id>/<path>` (Windows) with strict CSP and root containment.
pub fn serve_plugin_request(
    expected_plugin_id: &str,
    plugin_root: &Path,
    request_host: Option<&str>,
    request_path: &str,
) -> ProtocolResponse {
    if request_host.is_some_and(is_check_host) {
        return check_file(request_path)
            .unwrap_or_else(|| ProtocolResponse::error(404, b"not found"));
    }
    let expected_win_host = format!("{PLUGIN_SCHEME}.{expected_plugin_id}");
    match request_host {
        Some(h) if h == expected_plugin_id || h == expected_win_host => {}
        _ => return ProtocolResponse::error(403, b"forbidden host"),
    }

    match resolve_plugin_asset(plugin_root, request_path) {
        Ok(asset) if asset.bytes.len() > MAX_ASSET_BYTES => {
            ProtocolResponse::error(413, b"asset too large")
        }
        Ok(asset) => ProtocolResponse {
            status: 200,
            content_type: asset.mime,
            csp: Some(PLUGIN_CSP),
            body: asset.bytes,
        },
        Err(AssetError::Forbidden) => ProtocolResponse::error(403, b"forbidden"),
        Err(AssetError::NotFound) => ProtocolResponse::error(404, b"not found"),
        Err(AssetError::Io(_)) => ProtocolResponse::error(500, b"io error"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_plugin_protocol::{PanelArea, TrustTier};
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hikari-webview-proto-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn serves_valid_asset_with_strict_csp_and_blocks_traversal_and_wrong_host() {
        let base = temp_dir("serve");
        let root = base.join("plugin");
        std::fs::create_dir_all(root.join("ui")).unwrap();
        std::fs::write(root.join("ui/panel.html"), b"<h1>ok</h1>").unwrap();
        std::fs::write(base.join("secret.txt"), b"secret").unwrap();

        let ok = serve_plugin_request("demo", &root, Some("demo"), "/ui/panel.html");
        assert_eq!(ok.status, 200);
        assert_eq!(ok.content_type, "text/html; charset=utf-8");
        assert_eq!(ok.csp, Some(PLUGIN_CSP));
        assert_eq!(ok.body, b"<h1>ok</h1>");

        let win_ok =
            serve_plugin_request("demo", &root, Some("hikari-plugin.demo"), "/ui/panel.html");
        assert_eq!(win_ok.status, 200);

        assert_eq!(
            serve_plugin_request("demo", &root, Some("other"), "/ui/panel.html").status,
            403
        );
        assert_eq!(
            serve_plugin_request("demo", &root, Some("demo"), "/%2e%2e/secret.txt").status,
            403
        );
        assert_eq!(
            serve_plugin_request("demo", &root, Some("demo"), "/ui/missing.html").status,
            404
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_check_page_opens_once_and_only_as_the_first_page() {
        let check = "https://hikari-plugin.limits-check/limits.html#1-2";
        let page = "https://hikari-plugin.com.example.board/panel.html";

        let checked = AllowedNavigation::new("com.example.board", check);
        assert!(checked.allows(check));
        assert!(checked.allows(page));
        assert!(!checked.allows(check));

        let direct = AllowedNavigation::new("com.example.board", page);
        assert!(!direct.allows(check));
        assert!(!direct.allows("https://example.com/"));
    }

    #[test]
    fn validates_full_trust_and_entry_security() {
        let base = temp_dir("validate");
        std::fs::write(base.join("index.html"), b"<p>ok</p>").unwrap();

        let mut spec = WebViewPanelSpec {
            plugin_id: "com.example.board".into(),
            panel_id: "board".into(),
            dock_id: "plugin:com.example.board/board".into(),
            title: "Board".into(),
            icon: None,
            area: PanelArea::Right,
            minimum_size: (220, 100),
            entry: "index.html".into(),
            plugin_root: base.clone(),
            version: "1.0.0".into(),
            trust: TrustTier::Restricted,
        };
        assert_eq!(
            validate_panel_entry(&spec).unwrap_err(),
            FULL_TRUST_REQUIRED_ERROR
        );

        spec.trust = TrustTier::Unrestricted;
        assert!(validate_panel_entry(&spec).is_ok());

        spec.entry = "https://example.com/evil.html".into();
        assert!(validate_panel_entry(&spec).is_err());

        spec.entry = "../escape.html".into();
        assert!(validate_panel_entry(&spec).is_err());

        spec.entry = "missing.html".into();
        assert!(validate_panel_entry(&spec).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }
}

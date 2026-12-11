use std::path::{Component, Path, PathBuf};

/// Default Content-Security-Policy applied to every full-trust plugin web view panel.
pub const PLUGIN_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'none'";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedAsset {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetError {
    Forbidden,
    NotFound,
    Io(String),
}

impl std::fmt::Display for AssetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Forbidden => write!(f, "asset path forbidden"),
            Self::NotFound => write!(f, "asset not found"),
            Self::Io(e) => write!(f, "asset io error: {e}"),
        }
    }
}

impl std::error::Error for AssetError {}

/// Formats the panel origin URL for Linux WebKitGTK (`hikari-plugin://<id>/<path>`)
/// or Windows WebView2 (`https://hikari-plugin.<id>/<path>`).
pub fn plugin_origin_url(plugin_id: &str, path: &str, https_scheme: bool) -> String {
    let trimmed = path.trim_start_matches('/');
    if https_scheme {
        format!("https://hikari-plugin.{plugin_id}/{trimmed}")
    } else {
        format!("hikari-plugin://{plugin_id}/{trimmed}")
    }
}

/// Checks whether `uri` stays on `plugin_id`'s own custom-protocol origin
/// (matching both Linux `hikari-plugin://<id>/` and Windows `https://hikari-plugin.<id>/`).
pub fn is_same_origin_navigation(plugin_id: &str, uri: &str) -> bool {
    let rest = if let Some(r) = uri.strip_prefix("hikari-plugin://") {
        let Some(after) = r.strip_prefix(plugin_id) else {
            return false;
        };
        after
    } else if let Some(r) = uri.strip_prefix("https://hikari-plugin.") {
        let Some(after) = r.strip_prefix(plugin_id) else {
            return false;
        };
        after
    } else {
        return false;
    };
    rest.is_empty() || rest.starts_with('/') || rest.starts_with('?') || rest.starts_with('#')
}

fn percent_decode(input: &str) -> Result<String, AssetError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(AssetError::Forbidden);
            }
            let hi = hex_val(bytes[i + 1]).ok_or(AssetError::Forbidden)?;
            let lo = hex_val(bytes[i + 2]).ok_or(AssetError::Forbidden)?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| AssetError::Forbidden)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn mime_for_path(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("wasm") => "application/wasm",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Resolves a web view request path inside `plugin_root`, percent-decoding and enforcing
/// canonical root containment (rejects `..`, NUL bytes, backslashes, and escaping symlinks).
pub fn resolve_plugin_asset(
    plugin_root: &Path,
    request_path: &str,
) -> Result<ResolvedAsset, AssetError> {
    let path_only = request_path.split(['?', '#']).next().unwrap_or("");
    let decoded = percent_decode(path_only)?;
    if decoded.contains('\0') || decoded.contains('\\') {
        return Err(AssetError::Forbidden);
    }
    let rel_str = decoded.trim_start_matches('/');
    if rel_str.is_empty() {
        return Err(AssetError::Forbidden);
    }
    let mut candidate = PathBuf::new();
    for comp in Path::new(rel_str).components() {
        match comp {
            Component::Normal(seg) => candidate.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AssetError::Forbidden);
            }
        }
    }
    if candidate.as_os_str().is_empty() {
        return Err(AssetError::Forbidden);
    }
    let canonical_root =
        std::fs::canonicalize(plugin_root).map_err(|e| AssetError::Io(e.to_string()))?;
    let joined = canonical_root.join(&candidate);
    let canonical_target = match std::fs::canonicalize(&joined) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(AssetError::NotFound),
        Err(e) => return Err(AssetError::Io(e.to_string())),
    };
    if !canonical_target.starts_with(&canonical_root) {
        return Err(AssetError::Forbidden);
    }
    let meta = std::fs::metadata(&canonical_target).map_err(|e| AssetError::Io(e.to_string()))?;
    if !meta.is_file() {
        return Err(AssetError::Forbidden);
    }
    let bytes = std::fs::read(&canonical_target).map_err(|e| AssetError::Io(e.to_string()))?;
    let mime = mime_for_path(&canonical_target);
    Ok(ResolvedAsset {
        path: canonical_target,
        bytes,
        mime,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_urls_and_same_origin_check_cover_linux_and_windows() {
        assert_eq!(
            plugin_origin_url("com.example.board", "/ui/index.html", false),
            "hikari-plugin://com.example.board/ui/index.html"
        );
        assert_eq!(
            plugin_origin_url("com.example.board", "ui/index.html", true),
            "https://hikari-plugin.com.example.board/ui/index.html"
        );
        assert!(is_same_origin_navigation(
            "com.example.board",
            "hikari-plugin://com.example.board/ui/index.html?v=1"
        ));
        assert!(is_same_origin_navigation(
            "com.example.board",
            "https://hikari-plugin.com.example.board/ui/index.html"
        ));
        assert!(!is_same_origin_navigation(
            "com.example.board",
            "https://hikari-plugin.com.example.board.evil.test/"
        ));
        assert!(!is_same_origin_navigation(
            "com.example.board",
            "https://example.com/"
        ));
    }

    #[test]
    fn resolves_contained_assets_and_blocks_traversal_and_escape() {
        let base = std::env::temp_dir().join(format!("hikari-asset-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("plugin");
        let outside = base.join("outside");
        std::fs::create_dir_all(root.join("ui")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("ui/panel.html"), b"<h1>hi</h1>").unwrap();
        std::fs::write(outside.join("secret.txt"), b"nope").unwrap();

        let ok = resolve_plugin_asset(&root, "/ui/panel.html?t=1").unwrap();
        assert_eq!(ok.bytes, b"<h1>hi</h1>");
        assert_eq!(ok.mime, "text/html; charset=utf-8");

        assert_eq!(
            resolve_plugin_asset(&root, "/../outside/secret.txt"),
            Err(AssetError::Forbidden)
        );
        assert_eq!(
            resolve_plugin_asset(&root, "/%2e%2e/outside/secret.txt"),
            Err(AssetError::Forbidden)
        );
        assert_eq!(
            resolve_plugin_asset(&root, "/ui/panel.html%00.png"),
            Err(AssetError::Forbidden)
        );
        assert_eq!(
            resolve_plugin_asset(&root, "/ui/missing.html"),
            Err(AssetError::NotFound)
        );

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("ui/leak.txt"))
                .unwrap();
            assert_eq!(
                resolve_plugin_asset(&root, "/ui/leak.txt"),
                Err(AssetError::Forbidden)
            );
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}

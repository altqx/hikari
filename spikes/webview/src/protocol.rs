use http::{Method, Request, Response, StatusCode, header};
use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};

pub const PLUGIN_SCHEME: &str = "hikari-plugin";

pub const PLUGIN_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: blob:; font-src 'self'; connect-src 'none'; frame-src 'none'; \
    object-src 'none'; base-uri 'none'; form-action 'none'";

pub fn plugin_origin(plugin_id: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        format!("https://{PLUGIN_SCHEME}.{plugin_id}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("{PLUGIN_SCHEME}://{plugin_id}")
    }
}

pub fn plugin_url(plugin_id: &str, path: &str) -> String {
    let clean = path.trim_start_matches('/');
    format!("{}/{clean}", plugin_origin(plugin_id))
}

pub fn allow_navigation(plugin_id: &str, url: &str) -> bool {
    let expected_linux = format!("{PLUGIN_SCHEME}://{plugin_id}/");
    let expected_win_https = format!("https://{PLUGIN_SCHEME}.{plugin_id}/");
    let expected_win_http = format!("http://{PLUGIN_SCHEME}.{plugin_id}/");
    url.starts_with(&expected_linux)
        || url.starts_with(&expected_win_https)
        || url.starts_with(&expected_win_http)
}

pub fn allow_new_window(_url: &str) -> wry::NewWindowResponse {
    wry::NewWindowResponse::Deny
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn error_response(status: StatusCode, message: &'static str) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CONTENT_SECURITY_POLICY, PLUGIN_CSP)
        .header("X-Content-Type-Options", "nosniff")
        .body(Cow::Borrowed(message.as_bytes()))
        .expect("static response builds")
}

fn resolve_safe_path(root: &Path, raw_path: &str) -> Result<PathBuf, StatusCode> {
    let decoded = percent_decode(raw_path).ok_or(StatusCode::BAD_REQUEST)?;
    if decoded.contains('\0') || decoded.contains('\\') {
        return Err(StatusCode::FORBIDDEN);
    }
    let trimmed = decoded.trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }
    let rel = Path::new(trimmed);
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => {}
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(StatusCode::FORBIDDEN);
            }
        }
    }
    let canonical_root = root
        .canonicalize()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let candidate = canonical_root.join(rel);
    let canonical = candidate
        .canonicalize()
        .map_err(|_| StatusCode::NOT_FOUND)?;
    if !canonical.starts_with(&canonical_root) || !canonical.is_file() {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(canonical)
}

pub fn serve_plugin_request(
    expected_plugin_id: &str,
    root: &Path,
    request: &Request<Vec<u8>>,
) -> Response<Cow<'static, [u8]>> {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return error_response(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
    }
    let uri = request.uri();
    let host_ok = uri.host().is_some_and(|host| {
        host == expected_plugin_id || host == format!("{PLUGIN_SCHEME}.{expected_plugin_id}")
    });
    if !host_ok {
        return error_response(StatusCode::FORBIDDEN, "foreign plugin host");
    }
    let resolved = match resolve_safe_path(root, uri.path()) {
        Ok(path) => path,
        Err(status) => return error_response(status, "blocked"),
    };
    let bytes = match std::fs::read(&resolved) {
        Ok(b) => b,
        Err(_) => return error_response(StatusCode::NOT_FOUND, "not found"),
    };
    let body = if request.method() == Method::HEAD {
        Cow::Borrowed(&[][..])
    } else {
        Cow::Owned(bytes)
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime_for(&resolved))
        .header(header::CONTENT_SECURITY_POLICY, PLUGIN_CSP)
        .header("X-Content-Type-Options", "nosniff")
        .header(header::CACHE_CONTROL, "no-store")
        .body(body)
        .expect("response builds")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_plugin_dir() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("hikari-webview-proto-{nonce}"));
        fs::create_dir_all(dir.join("pkg")).unwrap();
        fs::write(dir.join("secret.txt"), b"top-secret").unwrap();
        fs::write(dir.join("pkg/index.html"), b"<h1>hi</h1>").unwrap();
        dir
    }

    #[test]
    fn serves_valid_file_with_strict_csp_and_blocks_traversal() {
        let dir = temp_plugin_dir();
        let root = dir.join("pkg");

        let ok_req = Request::get("hikari-plugin://demo/index.html")
            .body(Vec::new())
            .unwrap();
        let ok = serve_plugin_request("demo", &root, &ok_req);
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers()[header::CONTENT_SECURITY_POLICY], PLUGIN_CSP);
        assert_eq!(
            ok.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        assert_eq!(ok.body().as_ref(), b"<h1>hi</h1>");

        for bad_uri in [
            "hikari-plugin://demo/../secret.txt",
            "hikari-plugin://demo/%2e%2e/secret.txt",
            "hikari-plugin://other/index.html",
        ] {
            let req = Request::get(bad_uri).body(Vec::new()).unwrap();
            let resp = serve_plugin_request("demo", &root, &req);
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "uri: {bad_uri}");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn navigation_allows_only_same_plugin_origin() {
        assert!(allow_navigation("demo", "hikari-plugin://demo/panel.html"));
        assert!(allow_navigation(
            "demo",
            "https://hikari-plugin.demo/panel.html"
        ));
        assert!(!allow_navigation("demo", "hikari-plugin://evil/panel.html"));
        assert!(!allow_navigation("demo", "https://example.com/"));
        assert!(!allow_navigation("demo", "http://127.0.0.1:8080/"));
        assert!(!allow_navigation("demo", "file:///etc/passwd"));
        assert!(!allow_navigation("demo", "javascript:alert(1)"));
        assert!(!allow_navigation("demo", "data:text/html,<h1>x</h1>"));
    }
}
